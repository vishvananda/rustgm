#!/usr/bin/env python3
"""Compare PA40 host unwind cleanup and termination with the pinned Rust oracle."""
import argparse
from pathlib import Path
import resource
import signal
import subprocess
import sys

from backend import emit_object, load_tools
from course import ROOT, case_panic, load_cases, run_case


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


def observe(case, folder):
    observations = case["unwind_execution"]
    if not observations:
        raise ValueError("PA40 native case lacks runtime predictions")
    for observation in observations:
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    args = parser.parse_args()
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    version = subprocess.check_output(["rustc", "--version"], cwd=ROOT, text=True)
    if not version.startswith("rustc 1.98.0 "):
        raise ValueError("PA40 requires the pinned rustc 1.98.0 oracle")
    _, cases = load_cases(ROOT, "pa40", unit="unwind")
    native = [case for case in cases if "unwind_execution" in case]
    if {case_panic(case) for case in native} != {"abort", "unwind"}:
        raise ValueError("PA40 native fixtures must exercise both panic strategies")
    tools = load_tools(("cppgm",))
    app = str(args.app.resolve(strict=True))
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
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(error, file=sys.stderr)
        sys.exit(1)
