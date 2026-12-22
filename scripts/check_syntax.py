#!/usr/bin/env python3
"""Independent stable-rustc checks for explicitly classified syntax fixtures."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys

from case_inputs import source_bytes
from crate_graph import rustc_graph
from course import ROOT, case_edition, case_environment, case_lint_arguments, case_panic, default_jobs, load_cases, run_case
from course_suites import run_released, suite_paths
import rustc_oracle


def check_classification(case):
    metadata = case["rustc"]
    rustc_emission(metadata)
    for owner in (case, metadata):
        for key in ("diagnostic_contains", "diagnostic_excludes"):
            if key in owner and (not isinstance(owner[key], list) or not owner[key]
                                 or any(not isinstance(text, str) or not text for text in owner[key])):
                raise ValueError(f"{key} requires nonempty diagnostic text: {case['path']}")
    if metadata["kind"] == "fragment":
        return
    if metadata.get("status", 0) != case["exit_status"] and not metadata.get("reason"):
        raise ValueError(f"independent outcome mismatch requires an explicit reason: {case['path']}")


def rustc_emission(metadata):
    emit = metadata.get("emit", "metadata")
    if emit not in ("metadata", "obj"):
        raise ValueError("independent emission must be metadata or obj")
    if emit == "obj" and metadata["kind"] not in ("program", "library"):
        raise ValueError("object generation requires a complete program or library")
    return "--emit=" + emit


def expression_source(data, metadata):
    return (metadata.get("prefix", "fn main() { let _ = ").encode() + data
            + metadata.get("suffix", "; }\n").encode())


def rustc_arguments(case, default_name):
    """Preserve cfg arguments and the CLI's last explicit crate-name choice."""
    arguments = case.get("args", [])
    name = case.get("library", {}).get("crate_name", default_name)
    extra = []
    for index in range(0, len(arguments), 2):
        if arguments[index] == "--crate-name":
            name = arguments[index + 1]
        else:
            extra.extend(arguments[index:index + 2])
    if case.get("source_program"):
        extra.extend(["--cfg", "rustc_oracle"])
    return ["--crate-name", name, *extra]


def rustc_lint_arguments(case):
    if case["rustc"].get("default_lints", False):
        return case_lint_arguments(case)
    return ["--cap-lints", "allow"]


def check_configured_owners(metadata, output):
    if "configured" in metadata:
        actual = [value == b"true" for value in re.findall(rb"^configured \d+ (true|false)$", output, re.M)]
        if actual != metadata["configured"]:
            raise ValueError(f"configured owner facts disagree: {actual}, wanted {metadata['configured']}")


def diagnostic_text(declaration, stderr):
    for text in declaration.get("diagnostic_contains", []):
        if text not in stderr:
            raise ValueError(f"missing diagnostic text {text!r}")
    for text in declaration.get("diagnostic_excludes", []):
        if text in stderr:
            raise ValueError(f"unexpected diagnostic text {text!r}")


def rustc_diagnostic_text(stderr):
    """Exclude source excerpts while retaining labels and child diagnostic messages."""
    pending = [json.loads(line) for line in stderr.splitlines()]
    text = []
    while pending:
        row = pending.pop()
        text.extend(span["label"] for span in row.get("spans", []) if span.get("label"))
        if "message" in row:
            text.append(row["message"])
        pending.extend(row.get("children", []))
    return "\n".join(text)


def independent_rustc(stage, mode, case, case_directory):
    """Compile one classified case with pinned rustc in a fresh directory; return its result and output."""
    metadata = case["rustc"]
    kind = metadata["kind"]
    if kind not in ("program", "library", "predicate", "expression"):
        raise ValueError(f"unknown independent check kind: {kind}")
    fixture = ROOT / stage / case["path"]
    data = source_bytes(ROOT, stage, case)
    if case_directory.exists():
        shutil.rmtree(case_directory)
    case_directory.mkdir(parents=True)
    source = case_directory / fixture.name
    suffix = "" if kind == "predicate" else ".o" if metadata.get("emit") == "obj" else ".rmeta"
    binary = case_directory / ("output" + suffix)
    for auxiliary in case.get("auxiliary", []):
        original = ROOT / stage / auxiliary
        destination = case_directory / original.relative_to(fixture.parent)
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(original, destination)
    if kind == "predicate":
        source.write_text('fn main() { println!("{}", cfg!(' + metadata["predicate"] + ')); }\n')
    elif kind == "expression":
        source.write_bytes(expression_source(data, metadata))
    else:
        source.write_bytes(data)
    profile = ["-C", f"panic={case_panic(case, stage)}", "-C", "debug-assertions=off"]
    if "overflow_checks" in case:
        profile.append("-Coverflow-checks=" + ("yes" if case["overflow_checks"] else "no"))
    command = ["rustc", f"--edition={case_edition(case, stage)}", "--target", "x86_64-unknown-linux-gnu",
               *profile,
               *rustc_arguments(case, "syntax_check"), str(source), "-o", str(binary)]
    command += rustc_lint_arguments(case)
    if "diagnostic_contains" in metadata or "diagnostic_excludes" in metadata:
        command.append("--error-format=json")
    if kind != "predicate":
        mode = case.get("mode", mode)
        command += ["--crate-type=bin" if mode == "--emit-lowir" and kind != "library" else "--crate-type=lib",
                    rustc_emission(metadata)]
    if "crates" in case:
        command += rustc_graph(ROOT, stage, case, case_directory / "crates",
                               profile, case_environment(case))
    result = subprocess.run(command, capture_output=True, timeout=30, env=case_environment(case))
    (case_directory / "rustc.stderr").write_bytes(result.stderr)
    return result, binary


def rustc_verdict(stage, mode, case, case_directory):
    """Confirm the declared rustc outcome, and a predicate's value; raise when rustc disagrees."""
    metadata = case["rustc"]
    fixture = ROOT / stage / case["path"]
    result, binary = independent_rustc(stage, mode, case, case_directory)
    wanted = 0 if metadata["kind"] == "predicate" else metadata["status"]
    if result.returncode != wanted:
        raise ValueError(f"rustc disagreement: {fixture}: {result.returncode}, wanted {wanted}\n{result.stderr.decode(errors='replace')}")
    if "diagnostic_contains" in metadata or "diagnostic_excludes" in metadata:
        diagnostic_text(metadata, rustc_diagnostic_text(result.stderr))
    if metadata["kind"] != "predicate":
        return {"status": result.returncode}
    runtime = subprocess.run([str(binary)], capture_output=True, timeout=10)
    expected = b"true\n" if metadata["value"] else b"false\n"
    if runtime.returncode or runtime.stderr or runtime.stdout != expected:
        raise ValueError(f"independent predicate expectation is wrong: {fixture}: {runtime.stdout!r}")
    return {"status": result.returncode, "predicate": runtime.stdout.decode()}


def check_case(stage, mode, case, app, directory):
    """One independent check and whether rustc's verdict was reused; a declared stream fragment checks nothing."""
    metadata = case["rustc"]
    kind = metadata["kind"]
    if kind == "fragment":
        return False, False
    fixture = ROOT / stage / case["path"]
    record = rustc_oracle.key(ROOT, "syntax", stage, mode, case)
    reused = rustc_oracle.lookup(ROOT, record) is not None
    if not reused:
        rustc_oracle.store(ROOT, record, rustc_verdict(stage, mode, case, directory / case["path"].removesuffix(".rs")))
    _, actual = run_case(ROOT, stage, mode, case, [str(app)], 10)
    if actual[2] != f"{case['exit_status']}\n".encode():
        raise ValueError(f"candidate outcome disagreement: {fixture}: {actual[1]!r}")
    if "diagnostic_contains" in case or "diagnostic_excludes" in case:
        diagnostic_text(case, actual[1].decode(errors="replace"))
    check_configured_owners(metadata, actual[0])
    if kind == "predicate":
        expected = b"true\n" if metadata["value"] else b"false\n"
        facts = re.findall(rb"^attribute .*? cfg=(true|false) ", actual[0], re.M)
        if facts != [expected.strip()]:
            raise ValueError(f"cfg evaluation disagrees with rustc: {fixture}: {facts!r}")
    elif "enabled" in metadata:
        enabled = not re.search(rb"^attribute .*? cfg=false ", actual[0], re.M)
        if enabled != metadata["enabled"]:
            raise ValueError(f"configuration fact disagrees with declared ownership case: {fixture}")
    return True, reused


def check(stage, app, jobs=None, *, unit=None):
    jobs = default_jobs() if jobs is None else jobs
    if not 1 <= jobs <= 8:
        raise ValueError("independent check jobs must be between 1 and 8")
    paths = suite_paths(ROOT, stage, unit)
    manifest, cases = load_cases(ROOT, stage, unit=unit)
    # Reject malformed metadata before compiling any earlier case in the batch.
    for case in cases:
        check_classification(case)
    version = subprocess.check_output(["rustc", "--version"], text=True)
    if not version.startswith("rustc 1.98.0 "):
        raise ValueError(f"expected rustc 1.98.0, got {version.strip()}")
    directory = ROOT / "obj/rustc-syntax" / paths.evidence
    directory.mkdir(parents=True, exist_ok=True)

    def worker(case):
        return check_case(stage, manifest["mode"], case, app, directory)

    with ThreadPoolExecutor(max_workers=jobs) as pool:
        results = list(pool.map(worker, cases))
    count = sum(checked for checked, _ in results)
    if count == 0:
        raise ValueError("empty independent syntax check suite")
    reused = sum(reused for _, reused in results)
    print(f"PASS: {stage}: {count} independent rustc checks ({reused} recorded rustc verdicts reused); "
          f"{len(cases) - count} declared stream fragments")
    differences = sum(c.get("rustc", {}).get("status", 0) != c["exit_status"]
                      for c in cases if c["rustc"]["kind"] != "fragment")
    if differences:
        print(f"  {differences} documented acceptance differences, not acceptance equivalence")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", nargs="?")
    parser.add_argument("--released-units", action="store_true")
    parser.add_argument("--unit", help="exact declared component owned by this assignment")
    parser.add_argument("--app", type=Path, default=ROOT / "dev/rustgm")
    parser.add_argument("--jobs", type=int, choices=range(1, 9))
    args = parser.parse_args()
    if args.released_units and (args.stage or args.unit):
        parser.error("released-unit scheduling cannot select a stage or draft unit")
    if not args.released_units and args.stage is None:
        parser.error("a stage or --released-units is required")
    try:
        if args.released_units:
            run_released(ROOT, lambda stage, unit: check(stage, args.app.resolve(), args.jobs, unit=unit))
        else:
            check(args.stage, args.app.resolve(), args.jobs, unit=args.unit)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print(error, file=sys.stderr)
        sys.exit(1)
