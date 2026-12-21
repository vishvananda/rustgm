#!/usr/bin/env python3
"""Compare PA40 host unwind cleanup and termination with the pinned Rust oracle."""
import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import resource
import signal
import subprocess
import sys

from assignment_checks import coverage
from backend import emit_object, load_tools
from course import ROOT, case_panic, load_cases, run_case
from grade_host_tools import constant
import host_tools
import proc_macro_host


def command(args, folder, label, *, timeout=60, check=True):
    result = subprocess.run(args, cwd=ROOT, capture_output=True, timeout=timeout)
    (folder / (label + ".stdout")).write_bytes(result.stdout)
    (folder / (label + ".stderr")).write_bytes(result.stderr)
    if check and result.returncode:
        raise ValueError(f"{folder.name}: {label} exited {result.returncode}: "
                         + result.stderr.decode(errors="replace"))
    return result


def compile_case(case, observer, folder, app, tools):
    strategy = case_panic(case, "pa40")
    source, (lowir, diagnostics, status) = run_case(
        ROOT, "pa40", "--emit-lowir", case, [app], 30)
    if status != b"0\n" or diagnostics or not lowir:
        raise ValueError(f"{source}: could not lower ({status.strip()!r}): {diagnostics!r}")
    text, obj = folder / "candidate.lowir", folder / "candidate.o"
    text.write_bytes(lowir)
    emit_object(text, obj, tools)

    oracle = folder / "rustc.a"
    command(["rustc", "--edition=2024", "--crate-type=staticlib", "-C", f"panic={strategy}",
             str(source), "-o", str(oracle)], folder, "rustc")
    strict = ["c++", "-std=c++17", "-Wall", "-Wextra", "-Werror", str(observer)]
    for name, artifact in (("candidate", obj), ("oracle", oracle)):
        command([*strict, str(artifact), "-lm", "-ldl", "-pthread", "-o", str(folder / name)],
                folder, f"link-{name}")


@contextmanager
def execution(case_id):
    try:
        yield
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        coverage({"failed": [case_id], "executed": [], "compile_only": {}})
        raise
    coverage({"executed": [case_id], "compile_only": {}})


def observe(case, folder):
    observations = case["unwind_execution"]
    if not observations:
        raise ValueError("PA40 native case lacks runtime predictions")
    for index, observation in enumerate(observations):
        with execution(f"{case['path']}#{index}"):
            label = observation["case"]
            expected = -signal.SIGABRT if observation.get("signal") == "SIGABRT" else observation["status"]
            trace = observation["trace"].encode()
            for name in ("oracle", "candidate"):
                result = command([str(folder / name), label], folder, f"{name}-{label}",
                                 timeout=5, check=False)
                if result.returncode != expected or result.stdout != trace or (
                        name == "candidate" and result.stderr):
                    raise ValueError(f"{folder.name}/{label} {name}: "
                                     f"exit {result.returncode}, trace {result.stdout!r}, "
                                     f"stderr {result.stderr!r}")


def checked_fixture(tests, name, sha256):
    relative = Path(name)
    if relative.is_absolute() or ".." in relative.parts or relative.suffix != ".rs":
        raise ValueError(f"invalid PA40 workload fixture: {name}")
    source = tests / relative
    if hashlib.sha256(source.read_bytes()).hexdigest() != sha256:
        raise ValueError(f"PA40 workload fixture has changed: {name}")
    return source


def stdlib_cases():
    tests = ROOT / "pa40/tests/spec/native-unwind"
    manifest = json.loads((tests / "stdlib-unwind.json").read_text())
    if (manifest["schema"], manifest["target"], manifest["edition"], manifest["panic_strategy"]) != (
            1, "x86_64-unknown-linux-gnu", "2024", "unwind"):
        raise ValueError("invalid PA40 original runtime profile")
    source = checked_fixture(tests, manifest["path"], manifest["source_sha256"])
    macro = manifest["macro"]
    fixtures = {name: checked_fixture(tests, macro[name], macro["hashes"][name])
                for name in ("source", "consumer")}
    cases = manifest["cases"]
    labels = {case["case"] for case in cases}
    if not labels or len(labels) != len(cases):
        raise ValueError("PA40 original runtime needs distinct execution cases")
    return source, cases, fixtures, macro["output"], dependency_cases(tests, manifest)


def dependency_cases(tests, manifest):
    """A library guest whose only panics come from checked operations."""
    dependency = manifest["dependency"]
    library = dependency["library"]
    program = dependency["program"]
    labels = {case["case"] for case in dependency["cases"]}
    if labels != {"dependency", "local"}:
        raise ValueError("PA40 dependency workload needs its dependency and local cases")
    return {"name": library["name"],
            "library": checked_fixture(tests, library["path"], library["sha256"]),
            "program": checked_fixture(tests, program["path"], program["sha256"]),
            "cases": dependency["cases"]}


def original_runtime(app, source, cases):
    folder = ROOT / "obj/pa40-unwind/stdlib"
    folder.mkdir(parents=True, exist_ok=True)
    oracle = folder / "oracle"
    # Only this oracle needs the pinned const_eval_select intrinsic.
    command(["env", "RUSTC_BOOTSTRAP=1", "rustc", "--edition=2024", "-Cpanic=unwind",
             "-Coverflow-checks=yes", str(source), "-o", str(oracle)], folder, "rustc")
    candidate = host_tools.build(
        "pa40-unwinding",
        [{"name": "app", "edition": "2024", "path": "unwinding.rs", "cfg": []}],
        {"unwinding.rs": source}, app, timeout=300, panic_strategy="unwind")
    compare_runs(folder, oracle, candidate, cases, "")
    print(f"PASS: PA40: {len(cases)} executions agree with rustc using the original Rust panic runtime")


def dependency_runtime(app, dependency):
    """The dependency's checked operations panic and unwind as this crate's do."""
    folder = ROOT / "obj/pa40-unwind/dependency"
    folder.mkdir(parents=True, exist_ok=True)
    name = dependency["name"]
    library = folder / f"lib{name}.rlib"
    oracle = folder / "oracle"
    flags = ["--edition=2024", "-Cpanic=unwind", "-Coverflow-checks=yes"]
    command(["rustc", *flags, "--crate-type=rlib", "--crate-name", name,
             str(dependency["library"]), "-o", str(library)], folder, "rustc-library")
    command(["rustc", *flags, "--extern", f"{name}={library}", str(dependency["program"]),
             "-o", str(oracle)], folder, "rustc-program")
    candidate = host_tools.build(
        "pa40-dependency",
        [{"name": name, "edition": "2024", "path": "library.rs", "cfg": []},
         {"name": "app", "edition": "2024", "path": "program.rs", "cfg": []}],
        {"library.rs": dependency["library"], "program.rs": dependency["program"]}, app,
        timeout=300, panic_strategy="unwind")
    compare_runs(folder, oracle, candidate, dependency["cases"], "dependency/")
    print(f"PASS: PA40: {len(dependency['cases'])} executions agree with rustc on a dependency's "
          "checked operations")


def compare_runs(folder, oracle, candidate, cases, prefix):
    for case in cases:
        with execution(prefix + case["case"]):
            status = -signal.Signals[case["signal"]] if "signal" in case else case["status"]
            expected = (status, case["stdout"].encode(), case["stderr"].encode())
            for name, executable in [("oracle", oracle), ("candidate", candidate["executable"]["path"])]:
                result = command([str(executable), case["case"]], folder,
                                 f'{name}-{case["case"]}', timeout=5, check=False)
                actual = (result.returncode, result.stdout, result.stderr)
                if actual != expected:
                    raise ValueError(f'PA40 {name}/{case["case"]}: expected {expected!r}, got {actual!r}')


def macro_unwind(app, fixtures, expected):
    folder = ROOT / "obj/pa40-unwind/macro"
    folder.mkdir(parents=True, exist_ok=True)
    name = "pa40_macro"
    library = folder / f"lib{name}.so"
    program = folder / "oracle"
    command(["rustc", "--edition=2024", "--crate-name", name, "--crate-type=proc-macro",
             str(fixtures["source"]), "-o", str(library)], folder, "rustc-macro")
    command(["rustc", "--edition=2024", "--cfg", "rustc_oracle", "--extern", f"{name}={library}",
             str(fixtures["consumer"]), "-o", str(program)], folder, "rustc-program")
    oracle = command([str(program)], folder, "oracle", timeout=5)
    if oracle.stdout != expected.encode() or oracle.stderr:
        raise ValueError(f"PA40 rustc macro: stdout {oracle.stdout!r}, stderr {oracle.stderr!r}")
    root = "caught_panic.rs"
    graph = {"crate": name,
             "guests": [{"name": name, "edition": "2024", "path": root, "cfg": []}]}
    host = proc_macro_host.build_graph(graph, {root: fixtures["source"]}, app, timeout=300,
                                       panic_strategy="unwind")
    candidate = command([app, "--emit-expanded-crate", "--edition=2024",
                         "--proc-macro-extern", f'{name}={host["interface"]["path"]}',
                         "--proc-macro-host", f'{name}={host["executable"]["path"]}',
                         str(fixtures["consumer"])], folder, "candidate", timeout=30)
    actual = constant(candidate.stdout.decode(), "OUT")
    if actual != expected or candidate.stderr:
        raise ValueError(f"PA40 RustGM macro: OUT {actual!r}, stderr {candidate.stderr!r}")
    print("PASS: PA40: the macro catches its panic and matches rustc expansion")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--part", choices=("foreign", "stdlib"), help="run just one native family")
    args = parser.parse_args()
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    version = subprocess.check_output(["rustc", "--version"], cwd=ROOT, text=True)
    if not version.startswith("rustc 1.98.0 "):
        raise ValueError("PA40 requires the pinned rustc 1.98.0 oracle")
    app = str(args.app.resolve(strict=True))
    if args.part != "stdlib":
        foreign_unwind(app)
    if args.part != "foreign":
        source, cases, fixtures, expected, dependency = stdlib_cases()
        original_runtime(app, source, cases)
        dependency_runtime(app, dependency)
        with execution("macro-unwind"):
            macro_unwind(app, fixtures, expected)


def foreign_unwind(app):
    unit = None if (ROOT / "pa40/tests/manifest.json").is_file() else "unwind"
    _, cases = load_cases(ROOT, "pa40", unit=unit)
    native = [case for case in cases if "unwind_execution" in case]
    if {case_panic(case) for case in native} != {"abort", "unwind"}:
        raise ValueError("PA40 native fixtures must exercise both panic strategies")
    tools = load_tools(("cppgm",))
    count = 0
    for case in native:
        observer, = [name for name in case["auxiliary"] if Path(name).suffix == ".cc"]
        folder = ROOT / "obj" / "pa40-unwind" / Path(case["path"]).stem
        folder.mkdir(parents=True, exist_ok=True)
        compile_case(case, ROOT / "pa40" / observer, folder, app, tools)
        observe(case, folder)
        count += len(case["unwind_execution"])
    print(f"PASS: PA40: {count} RustGM executions agree with rustc on termination and destructor order")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(error, file=sys.stderr)
        sys.exit(1)
