"""Linkage and terminal-state regression probes for Linux x86-64."""
from pathlib import Path
import argparse
import json
import os
import re
import resource
import signal
import subprocess
import sys
import tempfile

SOURCES = Path(__file__).resolve().parent / "native"
sys.path.insert(0, str(Path.cwd() / "scripts"))
import backend


def run(*args, source=None, check=True, **env):
    process = subprocess.run(args, input=source, capture_output=True, timeout=60,
                             env=dict(os.environ, RUSTC_BOOTSTRAP="1", **env))
    if check and process.returncode:
        raise ValueError(f"{args[0]} exited {process.returncode}, {process.stderr[:380]!r}")
    return process


def transport(folder, compiler, kind, tools, evidence):
    files = SOURCES / kind
    artifact = folder / "provider.rgm"
    args = [compiler, "--emit-lowir", "--edition=2024", "--cap-lints=allow"]
    closure = kind == "closure"
    override = kind == "override"
    multiple = closure or override
    disambiguator = {"closure": "closure", "override": "transport"}.get(kind, kind)
    provider = {"closure": "api", "override": "base"}.get(kind, "provider")
    source = (files / f"{provider}.rs").read_bytes()
    publish = [*args, "--crate-type=lib", "--crate-name", provider,
               "--crate-disambiguator", disambiguator]
    if closure:
        publish.extend(["--source-profile", "bootstrap-bodies-v15"])
    if override:
        publish.extend(["--source-core", "base@transport", "--source-profile", "provided-contracts-v1"])
    if not multiple:
        rustlib = folder / "libprovider.rlib"
        rc = ["rustup", "run", "1.98.0", "rustc", "--edition=2024", "--crate-type=lib"]
        run(*rc, "--crate-name", provider, files / "provider.rs", "-o", rustlib)
        run(*rc, "--crate-name", "client", "--extern", f"provider={rustlib}",
            files / "client.rs", "-o", folder / "libclient.rlib")
        evidence["rustc"] = "accepted"
    ir = run(*publish, "--metadata-output", artifact, source=source).stdout
    repeat = folder / "repeat.rgm"
    replay = run(*publish, "--metadata-output", repeat, source=source).stdout
    if ir != replay or artifact.read_bytes() != repeat.read_bytes():
        raise ValueError("provider replay changed")
    units = [(provider, ir)]
    for name in (["left", "right"] if multiple else ["client"]):
        alias = "renamed" if name == "right" else provider
        client = [*args, "--extern", f"{alias}={artifact}"]
        if not multiple:
            client.append("--crate-type=lib")
        if not closure:
            client.extend(["--crate-name", "client", "--crate-disambiguator", disambiguator])
        if override:
            client.extend(["--source-client", "base@transport"])
        body = (files / f"{name}.rs").read_bytes()
        output = run(*client, source=body)
        checked = run(*client, "--metadata-self-check", source=body)
        if (output.stdout, output.stderr) != (checked.stdout, checked.stderr):
            raise ValueError(f"{name} changed under full metadata replay")
        if closure:
            # The portable provider uses indexed templates. Corrupt the copy
            # and check that neither admission path can consume a short file.
            repeat.write_bytes(artifact.read_bytes()[:-1])
            bad_client = [f"{alias}={repeat}" if arg == f"{alias}={artifact}" else arg
                          for arg in client]
            for flags in ([], ["--metadata-self-check"]):
                bad = run(*bad_client, *flags, source=body, check=False)
                if bad.returncode != 1 or bad.stdout or not bad.stderr:
                    raise ValueError(f"{name} failed to reject truncated metadata cleanly")
        units.append((name, output.stdout))
    evidence["metadata_replay"] = True
    if kind == "macro":
        return True
    objects = []
    for name, ir in units:
        lowir, obj = folder / f"{name}.lowir", folder / f"{name}.o"
        lowir.write_bytes(ir)
        backend.emit_object(lowir, obj, tools)
        if override and name != provider:
            # The published profile requires both test clients to be executables.
            # Remove only each synthetic entry and its private, empty fn main.
            entry = ir.split(b"function @main()", 1)[1].split(b"}", 1)[0]
            callees = re.findall(rb"call void @([^ (]+)\(\)", entry)
            if len(callees) != 1:
                raise ValueError("inspect new entry shape before isolating main")
            run("objcopy", "--localize-symbol=main", "--localize-symbol=" + callees[0].decode(), obj)
        objects.append(obj)
    driver = b'extern unsigned check(void); int main(void){return check()!=42;}'
    if multiple:
        driver = (f"extern unsigned char left(void),right(void); "
                  f"int main(void){{return left()!=7 || right()!={10 if closure else 21};}}").encode()
    binary = folder / "compare"

    result = run("cc", *objects, "-x", "c", "-", "-o", binary, source=driver, check=False)
    evidence["link"] = result.returncode
    if result.returncode:
        raise ValueError(result.stderr[:350])
    run(binary)
    evidence["values"] = [7, 10 if closure else 21] if multiple else [42]
    return True


def repoll(folder, compiler, tools, evidence):
    files = SOURCES / "repoll"
    source = files / "probe.rs"
    host = folder / "driver.o"
    run("c++", "-c", files / "observe.cc", "-o", host)
    rc = folder / "oracle"
    run("rustup", "run", "1.98.0", "rustc", "--edition=2024", "--cfg", "rustc_oracle",
        "-Awarnings", "-C", "panic=unwind", "-C", "linker=c++", "-C", f"link-arg={host}",
        "-C", "link-arg=-lstdc++", source, "-o", rc)
    ir = folder / "candidate.lowir"
    run(compiler, "--emit-lowir", "--edition=2024", "--panic=unwind", "--cap-lints=allow",
        "--source-core", "probe@pa43_async_unwinding", "--crate-name", "probe",
        "--crate-disambiguator", "pa43_async_unwinding", source, "-o", ir)
    passed = True
    for opt in ("oracle", "O0", "O3"):
        exe = folder / opt
        if opt != "oracle":
            obj = folder / (opt + ".o")
            run(tools["cppgm"], "-" + opt, "-c", ir, "-o", obj)
            run("c++", obj, host, "-o", exe)
        for extra in (False, True):
            result = run(exe, check=False, RUSTGM_REPOLL=str(int(extra)))
            events = result.stdout.decode().split()
            evidence[opt + ("_extra" if extra else "_control")] = [result.returncode, events]
            expected = ["10", "20", "21", "22"] + ([] if extra else ["90"])
            passed &= events == expected and result.returncode == (-signal.SIGABRT if extra else 0)
            if extra and opt == "oracle":
                passed &= b"resumed after completion" in result.stderr
    return passed


def rotations(folder, compiler, tools, evidence):
    """Sol 5de67cbd. Cross-check constant and dynamic scalar rotation in both directions."""
    files = SOURCES / "rotations"
    provider = Path("pa31/tests/grading/transport/declared-intrinsic-transport/provider.rs")
    declarations = provider.read_bytes() + b"\n" + (files / "declarations.rs").read_bytes()
    values = (files / "values.rs").read_bytes()
    # Use the public integer operations as the independent oracle. The
    # pinned core intrinsic itself only accepts unsigned FunnelShift types.
    oracle = (b"const fn rotate_right(x:i8,n:u32)->i8 {x.rotate_right(n)}\n"
              b"const fn rotate_left(x:u128,n:u32)->u128 {x.rotate_left(n)}\n" + values)
    obj = folder / "oracle.o"
    run("rustup", "run", "1.98.0", "rustc", "--edition=2024", "--crate-type=lib",
        "--emit=obj", "-Cpanic=abort", "-", "-o", obj, source=oracle)
    command = [compiler, "--emit-lowir", "--edition=2024", "--crate-type=lib",
               "--crate-name", "test", "--crate-disambiguator", "intrinsic",
               "--source-core", "test@intrinsic", "--source-profile", "module-body-operations-v14"]
    bad = run(*command, source=declarations + b"pub fn ptr()->fn(u32,u32)->u32{rotate_left::<u32>}",
              check=False)
    if (bad.returncode != 1 or bad.stdout or
            b"source intrinsic cannot be coerced or cast to a function pointer" not in bad.stderr):
        raise ValueError(f"invalid rotation function pointer: {bad.returncode} {bad.stderr[:300]!r}")
    ir = folder / "rotate.lowir"
    run(*command, "--metadata-output", folder / "rotate.rgm", "-o", ir,
        source=declarations + values)
    for opt in ("oracle", "O0", "O3"):
        if opt != "oracle":
            obj = folder / f"{opt}.o"
            run(tools["cppgm"], "-" + opt, "-c", ir, "-o", obj)
        exe = folder / opt
        run("cc", obj, files / "observer.c", "-o", exe)
        run(exe)
        evidence[opt] = True
    return True


def main():
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    tools = backend.load_tools(("cppgm",))
    results = {}
    for kind in ("closure", "override", "macro", "nested", "repoll", "rotations"):
        with tempfile.TemporaryDirectory(dir=args.work) as scratch:
            row = {"passed": False}
            try:
                if kind == "rotations":
                    row["passed"] = rotations(Path(scratch), args.app, tools, row)
                elif kind == "repoll":
                    row["passed"] = repoll(Path(scratch), args.app, tools, row)
                else:
                    row["passed"] = transport(Path(scratch), args.app, kind, tools, row)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                row["error"] = str(error)
            results[kind] = row
    (args.work / "native.json").write_text(json.dumps(results, indent=2) + "\n")
    print({k: v["passed"] for k, v in results.items()})
    return int(any(not row["passed"] for row in results.values()))


if __name__ == "__main__":
    raise SystemExit(main())
