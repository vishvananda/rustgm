#!/usr/bin/env python3
"""Compare an assignment's executable with pinned Rust over original std."""
import argparse
import json
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time

from assignment_checks import CARGO_REGRESSIONS, cargo_regressions, coverage
from course import ROOT, check_relative_path
from crate_qualification import Check, sha
import host_tools

# Keep the hosted graph below the CLI's source-guest cap (dev/bin/crates.rs).
SOURCE_GUEST_LIMIT = 64

# Linux x86 flags used by the hosted fixtures. Reject typos before a missing
# flag can turn a required runtime comparison into a compile-only result.
CPU_FLAGS = frozenset("""
    adx aes avx avx2 avx512_bf16 avx512_bitalg avx512_fp16 avx512_vbmi2
    avx512_vp2intersect avx512bw avx512cd avx512dq avx512f avx512ifma
    avx512vbmi avx512vl bmi1 bmi2 clflush clflushopt f16c fma fxsr gfni pclmulqdq
    pni rdrand rdseed rdtscp sha_ni sse2 sse4_1 sse4_2 ssse3 vaes vpclmulqdq xsave
""".split())


def required_features(plan):
    names = plan.get("required_cpu_features", [])
    if not isinstance(names, list) or not all(isinstance(flag, str) for flag in names):
        raise ValueError("required_cpu_features must be a list of CPU flags")
    flags = {"avx512_fp16" if flag == "avx512fp16" else flag for flag in names}
    if unknown := flags - CPU_FLAGS:
        raise ValueError(f"unknown required CPU features {', '.join(sorted(unknown))}")
    return flags


def cpu_features():
    try:
        cpu = Path("/proc/cpuinfo").read_text()
    except (FileNotFoundError, PermissionError):
        return set()
    flags = [set(line.partition(":")[2].split())
             for line in cpu.splitlines() if line.partition(":")[0].strip() == "flags"]
    return set.intersection(*flags) if flags else set()


def fixture(manifest):
    tests = manifest.parent
    name = f"{tests.parent.name}-{manifest.stem}"
    plan = json.loads(manifest.read_text())
    target, edition, panic = plan["target"], plan["edition"], plan["panic_strategy"]
    if ((plan["schema"], target) != (1, "x86_64-unknown-linux-gnu")
            or edition not in ("2015", "2018", "2021", "2024")
            or panic not in ("abort", "unwind")):
        raise ValueError(f"unrecognized hosted profile in {manifest}")
    toolchain = plan.get("rustc_oracle_toolchain", "")
    if "rustc_oracle_toolchain" in plan and (
            not isinstance(toolchain, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", toolchain)):
        raise ValueError(f"hosted oracle toolchain must be an exact Rust release in {manifest}")
    abort = plan.get("expected_abort", False)
    if type(abort) is not bool or (abort and (panic != "abort" or "compile_error" in plan)):
        raise ValueError(f"invalid expected_abort in {manifest}")
    optimized = plan.get("also_test_installed_o3", False)
    if type(optimized) is not bool or (optimized and "compile_error" in plan):
        raise ValueError(f"invalid also_test_installed_o3 in {manifest}")
    if "installed_o3_overflow_checks" in plan and (
            not optimized or type(plan["installed_o3_overflow_checks"]) is not bool):
        raise ValueError(f"invalid installed_o3_overflow_checks in {manifest}")
    if "lowir_checks" in plan:
        if not optimized:
            raise ValueError(f"LowIR checks require installed -O3 execution in {manifest}")
        lowir_checks(plan["lowir_checks"])
    cfg = plan.get("cfg", [])
    if not isinstance(cfg, list) or any(not isinstance(flag, str) or not flag.isidentifier() for flag in cfg):
        raise ValueError(f"invalid cfg names in {manifest}")
    path = plan["source"]
    check_relative_path(path, name)
    source = (tests / path).resolve(strict=True)
    if not source.is_relative_to(tests) or sha(source) != plan["source_sha256"]:
        raise ValueError(f"hosted source changed: {path}")
    return name, plan, source


def compile_options(plan, *, optimized=False):
    overflow = "no" if optimized and not plan.get("installed_o3_overflow_checks", True) else "yes"
    return [*(f"--cfg={flag}" for flag in plan.get("cfg", [])),
            f"--edition={plan['edition']}", f"--target={plan['target']}",
            *(["-Copt-level=3"] if optimized else []),
            f"-Cpanic={plan['panic_strategy']}", f"-Coverflow-checks={overflow}", "-Cdebug-assertions=off"]


def bootstrap_env(plan):
    return {"RUSTC_BOOTSTRAP": "1"} if plan.get("rustc_bootstrap") else None


def oracle(check, plan, source, *, execute=True, optimized=False):
    oracle = check.folder / "oracle"
    cfg = compile_options(plan, optimized=optimized)
    if plan.get("rustc_oracle_cfg"):
        cfg.append("--cfg=rustc_oracle")
    rejection = plan.get("compile_error")
    status = rejection["rustc_status"] if rejection else 0
    toolchain = plan.get("rustc_oracle_toolchain")
    rustc = ["rustup", "run", toolchain, "rustc"] if toolchain else ["rustc"]
    check.run("rustc", [*rustc, *cfg, source, "-o", oracle],
              expected=status,
              codes=(rejection["rustc"],) if status else (),
              timeout=30, environment=bootstrap_env(plan))
    if not rejection and execute:
        compare(check, "rustc-run", oracle, plan)


def check_rejection(name, plan, source, check, guests, cache):
    # One assembled standard library can serve all the rejected guests.
    # Inspect only the receipt for the compilation that actually started.
    target = None

    def remember_target(sources, folder, key):
        nonlocal target
        target = folder / "target"
        return {}

    try:
        host_tools.build(name, guests, {"main.rs": source}, check.app, cache=cache,
                         timeout=300, optimization=0, prepare=remember_target,
                         panic_strategy=plan["panic_strategy"])
    except ValueError:
        if target is not None and (target / "receipt.json").is_file():
            receipt = json.loads((target / "receipt.json").read_text())
            command = receipt.get("command", {})
            if command.get("status") == 1 and command.get("timed_out") is False:
                stderr = (target / "compile.stderr").read_text()
                if plan["compile_error"]["rustgm"] in stderr:
                    # A rejection stops host_tools before its normal cleanup.
                    # Retain the receipt and diagnostics, as for a successful build.
                    shutil.rmtree(target.parent / "sources")
                    (target / "program.lowir").unlink(missing_ok=True)
                    return
        raise
    raise ValueError(f"{name} unexpectedly compiled over original std")


def missing_features(plan, supported, policy):
    missing = required_features(plan) - supported
    if missing and not (policy == "supported" or (
            policy == "avx512" and all(flag.startswith("avx512") for flag in missing))):
        raise ValueError(f"execution requires CPU features {', '.join(sorted(missing))}")
    return sorted(missing)


def qualify(app, manifest, out, *, cpu_policy="strict", rejection_cache=None):
    name, plan, source = fixture(manifest)
    check = Check(app, out)
    guests = [{"name": "app", "edition": plan["edition"], "path": "main.rs", "cfg": plan.get("cfg", [])}]
    if "compile_error" in plan:
        oracle(check, plan, source)
        check_rejection(name, plan, source, check, guests, rejection_cache or check.folder / "cache")
        coverage({"executed": [], "compile_only": {}, "rejected": [name]})
        print(f"PASS: {name} rejected by RustGM, pinned Rust compile status "
              f"{plan['compile_error']['rustc_status']}. Evidence {check.folder}")
        return
    missing = missing_features(plan, cpu_features(), cpu_policy)
    oracle(check, plan, source, execute=not missing)
    result = host_tools.build(name, guests, {"main.rs": source}, check.app,
                              cache=check.folder / "cache", timeout=300, optimization=0,
                              panic_strategy=plan["panic_strategy"])
    if missing:
        coverage({"executed": [], "compile_only": {name: missing}})
        print(f"Compile only {name} (CPU lacks {', '.join(missing)})")
        return
    compare(check, "rustgm-run", result["executable"]["path"], plan)
    coverage({"executed": [name], "compile_only": {}})
    print(f"PASS: {name} matches pinned Rust over original std. Evidence {check.folder}")


def compare(check, name, program, plan, args=()):
    status = -signal.SIGABRT if plan.get("expected_abort") else 0
    result = check.run(name, [program, *args], status, timeout=10)
    if result.stdout != plan["stdout"].encode() or result.stderr:
        raise ValueError(f"{name} produced stdout {result.stdout!r} and stderr {result.stderr!r}")


def qualify_batch(app, manifests, out, *, cpu_policy="strict"):
    """Build bounded hosted graphs and run each supported fixture in its own process."""
    cases = [fixture(path.resolve(strict=True)) for path in manifests]
    if any("compile_error" in plan for _, plan, _ in cases):
        raise ValueError("hosted batch requires executable fixtures")
    names = [name for name, _, _ in cases]
    if not cases or len(set(names)) != len(cases):
        raise ValueError("hosted batch requires unique fixture identities")
    strategies = {plan["panic_strategy"] for _, plan, _ in cases}
    if len(strategies) != 1:
        raise ValueError("hosted batch requires a common panic strategy")
    strategy, = strategies
    # host_tools prepends the actual std graph and batch_sources adds app.
    std_guests = host_tools.session((), panic_strategy=strategy)["guests"]
    capacity = SOURCE_GUEST_LIMIT - len(std_guests) - 1
    if capacity <= 0:
        raise ValueError("the hosted std graph leaves no fixture guest slots")
    if len(cases) <= capacity:
        return qualify_graph(app, cases, out, strategy, cpu_policy=cpu_policy)
    for part, offset in enumerate(range(0, len(cases), capacity), start=1):
        group = cases[offset:offset + capacity]
        print(f"Hosted graph {part}: {len(group)} fixtures", flush=True)
        qualify_graph(app, group, out / f"part-{part:02}", strategy, cpu_policy=cpu_policy)
    return None


def qualify_graph(app, cases, out, strategy, *, cpu_policy):
    folder = out.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    inputs, guests, executable = batch_sources(cases, folder)
    supported = cpu_features()
    runtime = []
    compile_only = {}
    for name, plan, source in cases:
        missing = missing_features(plan, supported, cpu_policy)
        check = Check(app, folder / name)
        try:
            oracle(check, plan, source, execute=not missing)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            coverage({"failed": [name], "executed": [], "compile_only": {}})
            raise ValueError(f"{name} oracle failed: {error}") from error
        if missing:
            compile_only[name] = sorted(missing)
        else:
            runtime.append((name, check, plan))
    result = host_tools.build("hosted-fixture-batch", guests, inputs, app,
                              cache=folder / "cache", timeout=300, optimization=0,
                              panic_strategy=strategy)
    program = result["executable"]["path"]
    executed = []
    for name, check, plan in runtime:
        try:
            compare(check, "rustgm-run", program, plan, (executable[name],))
            executed.append(name)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            coverage({"failed": [name], "executed": executed, "compile_only": compile_only})
            raise ValueError(f"{name} execution failed: {error}") from error
    record = {"executed": executed, "compile_only": compile_only,
              "available_cpu_features": sorted(supported & CPU_FLAGS)}
    (folder / "coverage.json").write_text(json.dumps(record, indent=2) + "\n")
    coverage(record)
    for name, features in compile_only.items():
        print(f"Compile only {name} (CPU lacks {', '.join(features)})")
    print(f"Hosted batch compiled {len(cases)} fixtures over original std and compared "
          f"{len(runtime)} native results with pinned Rust.")
    return result


def batch_sources(cases, folder):
    generated = folder / "guests"
    generated.mkdir()
    inputs = {}
    guests = []
    selectors = {}
    arms = []
    for index, (name, plan, original) in enumerate(cases):
        crate = f"fixture_{index}"
        relative = f"{crate}.rs"
        root = generated / relative
        root.write_bytes(original.read_bytes() + b"\npub fn run_fixture() { main(); }\n")
        inputs[relative] = root
        guests.append({"name": crate, "edition": plan["edition"], "path": relative, "cfg": plan.get("cfg", [])})
        selectors[name] = str(index)
        arms.append(f'        Some("{index}") => {crate}::run_fixture(),\n')
    main = generated / "main.rs"
    main.write_text(
        "fn main() {\n    match std::env::args().nth(1).as_deref() {\n"
        + "".join(arms)
        + "        _ => std::process::exit(64),\n    }\n}\n"
    )
    inputs["main.rs"] = main
    guests.append({"name": "app", "edition": "2024", "path": "main.rs", "cfg": []})
    return inputs, guests, selectors


def lowir_checks(rows):
    """Each check names a definition, its direct-call graph or the whole module."""
    if not isinstance(rows, list) or not rows:
        raise ValueError("expected nonempty LowIR checks")
    checks = []
    for row in rows:
        match = (re.fullmatch(r"(@[^\s(),]+|\*) (has|lacks|reaches|avoids) (.+)", row)
                 if isinstance(row, str) else None)
        if not match:
            raise ValueError(f"invalid LowIR check {row!r}")
        symbol, verb, expression = match.groups()
        if symbol == "*" and verb in ("reaches", "avoids"):
            raise ValueError(f"call graph requires a named function in {row!r}")
        try:
            checks.append((symbol, verb, re.compile(expression, re.MULTILINE)))
        except re.error as error:
            raise ValueError(f"invalid LowIR pattern in {row!r}") from error
    return checks


def check_lowir(text, rows):
    functions = {match[1]: match[0] for match in re.finditer(
        r"^function (@[^\s(),]+)\(.*?^\}", text, re.MULTILINE | re.DOTALL)}
    # A function can also be reified and called through a pointer.
    references = re.compile(r"\b(?:(?:call|invoke)\s+\S+\s+|addr\s+)(@[^\s(),]+)")

    def search(symbol, verb, pattern):
        if symbol == "*":
            return pattern.search(text) is not None
        if symbol not in functions:
            raise ValueError(f"LowIR is missing function {symbol}")
        seen, stack = set(), [symbol]
        while stack:
            target = stack.pop()
            if target in seen or target not in functions:
                continue
            seen.add(target)
            body = functions[target]
            if pattern.search(body):
                return True
            if verb in ("reaches", "avoids"):
                stack.extend(references.findall(body))
        return False

    failed = [row for row, (symbol, verb, pattern) in zip(rows, lowir_checks(rows), strict=True)
              if search(symbol, verb, pattern) != (verb in ("has", "reaches"))]
    if failed:
        raise ValueError("failed LowIR checks\n" + "\n".join(failed))


def qualify_installed(app, manifests, out, *, cpu_policy):
    """Exercise the PA45 command line and its compiled std for every crate."""
    from grade_cargo import toolchain
    from rustgm_toolchain import executable

    compiler = toolchain(executable(app))
    supported = cpu_features()
    for manifest in manifests:
        name, plan, source = fixture(manifest)
        rejection = plan.get("compile_error")
        missing = [] if rejection else missing_features(plan, supported, cpu_policy)
        modes = (False, True) if plan.get("also_test_installed_o3") else (False,)
        try:
            for optimized in modes:
                folder = out / name
                check = Check(compiler, folder / "optimized" if optimized else folder)
                binary = check.folder / "program"
                oracle(check, plan, source, execute=not missing, optimized=optimized)
                options = compile_options(plan, optimized=optimized)
                check.run("rustgm", [compiler, *options, source, "-o", binary],
                          expected=1 if rejection else 0,
                          codes=(rejection["rustgm"],) if rejection else (),
                          environment=bootstrap_env(plan))
                if not rejection and not missing:
                    compare(check, "rustgm-run", binary, plan)
                if optimized and "lowir_checks" in plan:
                    output = check.folder / "program.lowir"
                    check.run("rustgm-lowir", [compiler, *options, "--emit=llvm-ir", source, "-o", output],
                              environment=bootstrap_env(plan))
                    check_lowir(output.read_text(), plan["lowir_checks"])
                    output.unlink()
            if rejection:
                coverage({"executed": [], "compile_only": {}, "rejected": [name]})
            elif missing:
                coverage({"executed": [], "compile_only": {name: missing}})
            else:
                coverage({"executed": [name], "compile_only": {}})
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            coverage({"failed": [name], "executed": [], "compile_only": {}})
            raise ValueError(f"{name}: {error}") from error
        action = "rejected" if rejection else "compiled only" if missing else "executed"
        print(f"PASS: {name} {action} with both compilers", flush=True)
    print(f"Compared {len(manifests)} fixtures using the installed standard library. Evidence {out}")


def qualify_assignment(app, stage, out, *, cpu_policy="strict"):
    """Keep negative contracts separate and share each positive hosted graph."""
    if stage == "pa45":
        suite = json.loads((ROOT / CARGO_REGRESSIONS).read_bytes())
        manifests = [ROOT / path for path in cargo_regressions(suite)]
        return qualify_installed(app, manifests, out, cpu_policy=cpu_policy)
    manifests = sorted((ROOT / stage / "tests").glob("hosted-*.json"))
    if not manifests:
        raise ValueError(f"{stage} has no hosted fixtures")
    batches = {}
    for manifest in manifests:
        name, plan, _ = fixture(manifest)
        if "compile_error" in plan:
            try:
                qualify(app, manifest, out / name, rejection_cache=out / "cache")
            except (OSError, ValueError, subprocess.SubprocessError):
                coverage({"failed": [name], "executed": [], "compile_only": {}})
                raise
        else:
            batches.setdefault(plan["panic_strategy"], []).append(manifest)
    for panic, group in sorted(batches.items()):
        print(f"{stage.upper()} hosted {panic} profile: {len(group)} fixtures", flush=True)
        qualify_batch(app, group, out / panic, cpu_policy=cpu_policy)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    selection = parser.add_mutually_exclusive_group(required=True)
    selection.add_argument("--manifest", type=Path)
    selection.add_argument("--installed-manifest", type=Path,
                           help="check one manifest with the PA45 driver and its installed libraries")
    selection.add_argument("--batch", type=Path, nargs="+")
    selection.add_argument("--assignment", choices=(
        "pa26", "pa27", "pa28", "pa30", "pa31", "pa42", "pa43", "pa44", "pa46", "pa45"))
    policy = parser.add_mutually_exclusive_group()
    policy.add_argument("--allow-missing-avx512", dest="cpu_policy", action="store_const",
                        const="avx512", help="allow compile-only results for missing AVX-512 flags")
    policy.add_argument("--run-supported", dest="cpu_policy", action="store_const", const="supported",
                        help="compile and link all fixtures and execute every CPU-compatible case")
    policy.add_argument("--require-runtime", dest="cpu_policy", action="store_const", const="strict",
                        help="require the host to support every selected fixture")
    parser.add_argument("--out", type=Path, default=ROOT / "obj/hosted-fixtures" / str(time.time_ns()))
    args = parser.parse_args()
    if args.cpu_policy is None:
        paths = args.batch or ([args.manifest] if args.manifest else [])
        pa42 = args.assignment == "pa42" or (paths and all(p.resolve().parent == ROOT / "pa42/tests" for p in paths))
        args.cpu_policy = "supported" if pa42 else "strict"
    try:
        if args.installed_manifest:
            qualify_installed(args.app, [args.installed_manifest.resolve(strict=True)], args.out,
                              cpu_policy=args.cpu_policy)
        elif args.batch:
            qualify_batch(args.app, args.batch, args.out, cpu_policy=args.cpu_policy)
        elif args.assignment:
            qualify_assignment(args.app, args.assignment, args.out, cpu_policy=args.cpu_policy)
        else:
            qualify(args.app, args.manifest.resolve(strict=True), args.out, cpu_policy=args.cpu_policy)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: hosted fixture: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
