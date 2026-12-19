#!/usr/bin/env python3
"""Run independent progress checks or a complete grade in an exported assignment tree."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

import assignment_checks as checks
from host_process import digest
from self_host_cache import INVALID, publish

ROOT = Path(__file__).resolve().parents[1]
CASE_GATES = ("text", "consumers", "host-tools", "cargo")
FAMILY_GATES = ("host-tools", "cargo")
PHASES = {"stage1": "stage1", "stage2": "stage2", "ladder": "test-through-pa24",
          "compare": "compare", "negative-controls": "negative-controls"}


def select(spec, args):
    gates = spec[args.mode]
    if args.mode != "progress" and (args.gate or args.case or args.family):
        raise ValueError("gate and case selection requires progress mode")
    if args.gate:
        gates = [args.gate]
    if not gates:
        raise ValueError("no ordinary gate for this milestone. Select progress or full")
    allowed = set(spec["full"])
    if args.stage == "pa37":
        allowed.update(PHASES)
    if set(gates) - allowed:
        raise ValueError(f"{args.stage} has no such gate")
    if args.case and gates[0] not in CASE_GATES or args.family and gates[0] not in FAMILY_GATES:
        raise ValueError("invalid filter for this gate")
    return gates


def graded_cases(args, gate, folder):
    base = ["--app", str(args.app), "--jobs", str(args.jobs), "--evidence-root", str(folder)]
    options = [f"--case={case}" for case in args.case] + [f"--family={family}" for family in args.family]
    if gate == "host-tools":
        return [sys.executable, "scripts/storage.py", "run", "--no-prune", "--", sys.executable,
                "scripts/grade_host_tools.py", "--stage", args.stage, *base, *options]
    if gate == "cargo":
        return [sys.executable, "scripts/storage.py", "run", "--no-prune", "--", sys.executable,
                "scripts/grade_cargo.py", *base, *options]
    grader = "course" if gate == "text" else "grade_consumers"
    if gate == "text":
        options.append("--compact-evidence")
    return [sys.executable, f"scripts/{grader}.py", args.stage, *base, *options]


def command(args, gate, spec, folder):
    if gate in CASE_GATES:
        return graded_cases(args, gate, folder)
    target = PHASES[gate] if gate in PHASES else spec["gates"][gate]["target"]
    result = ["make", "-C", args.stage, target, f"RUSTGM_TEST_JOBS={args.jobs}",
              f"RUSTGM_TEST_APP={args.app}"]
    if gate in ("hosted", "targets", "source-transport"):
        result.append(f"RUSTGM_CHECK_OUT={folder / 'scratch'}")
    if gate == "self-hosting" or gate in PHASES:
        pa = args.stage.upper()
        result += [f"{pa}_ARTIFACT={args.artifact}", f"{pa}_OPT_LEVEL=3",
                   f"{pa}_WORK={ROOT / 'obj' / args.stage}",
                   f"{pa}_ARGS=" + ("--force-rebuild" if args.force_rebuild else "")]
    return result


def case_results(args, gate, folder, row):
    path, report = checks.read_results(folder)
    cases = report["rows" if gate in FAMILY_GATES else "cases"]
    row.update(evidence=str(path), count=len(cases), scope=report["scope"],
               failures=[{"case": checks.case_id(gate, item),
                          "errors": item.get("errors", [item.get("error", "failed")])}
                         for item in cases if item["passed"] is not True])
    if row["status"] == 0:
        if args.case or args.family:
            if (not cases or report["scope"] != "filtered" or report["passed"] is not True
                    or report["app_sha256"] != args.sha or row["failures"]):
                raise ValueError("incomplete filtered evidence")
        else:
            checks.verify_results(ROOT, args.stage, gate, report, args.app, args.sha,
                                  checks.expected(ROOT, args.stage, gate))


def ladder_results(args, spec, row, started):
    """Include fresh stage 1 failures even if the outer driver could not finish."""
    name = "ladder-receipt.json" if args.stage == "pa37" else "full-ladder-receipt.json"
    path = ROOT / "obj" / args.stage / name
    if not path.is_file() or path.stat().st_mtime_ns < started:
        if row["status"] == 0:
            raise ValueError("missing fresh stage 1 ladder receipt")
        return
    receipt = json.loads(path.read_bytes())
    row["ladder"] = str(path)
    row["failures"] = [{"check": check["check"], "cases": check.get("failures", []),
                        "log": check["log"]} for check in receipt["checks"] if check["passed"] is not True]
    row["ladder_coverage"] = {check["check"]: check["coverage"] for check in receipt["checks"] if "coverage" in check}
    if row["status"] == 0:
        labels = [check["check"] for check in receipt["checks"]]
        if (receipt["passed"] is not True or receipt["scope"] != "full" or row["failures"]
                or sorted(labels) != sorted(spec["gates"]["self-hosting"]["ladder_checks"])
                or any(check["status"] != 0 for check in receipt["checks"])
                or digest(Path(receipt["stage1_binary"])) != receipt["stage1_sha256"]):
            raise ValueError("incomplete stage 1 ladder evidence")


def execute(args, gate, spec, work, env):
    folder = work / gate
    folder.mkdir()
    cmd = command(args, gate, spec, folder)
    row = {"gate": gate, "command": cmd, "passed": False, "status": None,
           "log": str(folder), "failures": []}
    started = time.time_ns()
    try:
        with (folder / "stdout").open("wb") as stdout, (folder / "stderr").open("wb") as stderr:
            result = subprocess.run(cmd, cwd=ROOT, stdout=stdout, stderr=stderr,
                                    env={**env, "RUSTGM_COVERAGE_FILE": str(folder / "coverage.jsonl")})
        row["status"] = result.returncode
        if gate in CASE_GATES:
            case_results(args, gate, folder, row)
            if gate != "text" and result.returncode == 0:
                checks.retire_passed_work(folder, args.stage)
        if gate == "hosted" or (gate == "native" and args.stage == "pa40"):
            row["coverage"] = checks.read_coverage(folder)
            row["count"] = sum(len(batch.get(field, [])) for batch in row["coverage"]
                               for field in ("executed", "compile_only", "rejected", "failed"))
            row["failures"] = [{"case": name} for part in row["coverage"] for name in part.get("failed", [])]
            if result.returncode == 0:
                checks.verify_coverage(row["coverage"], spec["gates"][gate]["case_ids"])
        if gate == "self-hosting":
            ladder_results(args, spec, row, started)
            name = "summary.json" if args.stage == "pa37" else "complete-summary.json"
            path = ROOT / "obj" / args.stage / name
            if result.returncode == 0:
                summary = json.loads(path.read_bytes())
                if args.sha is None:
                    args.sha = digest(args.app)
                if (summary["passed"] is not True or summary["stage"] != args.stage
                        or summary["optimization"] != 3 or summary["artifact"] != args.artifact
                        or summary["stage0_sha256"] != args.sha):
                    raise ValueError("self-host result does not match the graded seed or profile")
                row.update(evidence=str(path), stages=summary)
        if result.returncode == 0:
            if gate == "stage1":
                args.sha = digest(args.app)
            scratch = folder / "scratch"
            if scratch.is_dir() and not scratch.is_symlink() and not any(scratch.rglob(".keep-artifacts")):
                shutil.rmtree(scratch)
            row["passed"] = True
    except INVALID as error:
        row["error"] = str(error)
    if not row["passed"]:
        row["diagnostic"] = (folder / "stderr").read_text(errors="replace")[-2000:]
    return row


def verify(args, export, work, report):
    spec = export["verification"]["stages"][args.stage]
    gates = select(spec, args)
    report.update(required=spec["full"], selected=gates, deferred=[g for g in spec["full"] if g not in gates],
                  source_commit=export["source_commit"])
    env = {k: v for k, v in os.environ.items() if k not in {
        "RUSTGM_HOST_TOOL_ARGS", "PA38_ARGS", "PA39_ARGS", "CONSUMER_ARGS", "PA37_ARGS",
        "PA45_ARGS", "RUSTGM_STAGE0", "MAKEFLAGS", "MFLAGS", "MAKEOVERRIDES", "PA37_LADDER_THROUGH"}}
    default = (ROOT / "obj/student/release/rustgm").resolve()
    if ({"self-hosting", "stage1"} & set(gates)) and args.app and args.app.resolve() != default:
        raise ValueError("self-hosting must refresh and use the Cargo seed from this checkout")
    if args.app is None:
        if set(gates) - set(PHASES) - {"self-hosting"}:
            subprocess.run(["make", "all"], cwd=ROOT, env=env, stdout=sys.stderr, check=True)
        args.app = default
    args.app = args.app.resolve()
    # The driver refreshes the seed itself for PA37, even when one already exists.
    args.sha = digest(args.app) if args.app.is_file() and gates not in (["self-hosting"], ["stage1"]) else None
    for gate in gates:
        row = execute(args, gate, spec, work, env)
        report["gates"].append(row)
    report.update(app=str(args.app), app_sha256=args.sha)
    if args.sha and digest(args.app) != args.sha:
        raise ValueError("the candidate changed during verification")
    report["passed"] = all(r["passed"] for r in report["gates"])
    report["accepted"] = args.mode == "full" and report["passed"] and gates == spec["full"]


def retire_runs(base, current):
    """Hold the bucket lock. Keep the newest pass and failure, plus explicit pins."""
    kept = set()
    for run in sorted(base.glob("run-*"), reverse=True):
        if run.is_symlink() or not run.is_dir() or not run.name[4:].isdecimal():
            continue
        marker = run / ".verification-run"
        if marker.is_symlink() or not marker.is_file() or marker.read_text() != str(run):
            continue
        if any(run.rglob(".keep-artifacts")):
            continue
        status = run / "verification.json"
        if status.is_file():
            try:
                data = json.loads(status.read_bytes())
                outcome = data["passed"]
            except INVALID:
                continue
            if outcome not in kept or run == current:
                kept.add(outcome)
                continue
        if run != current:
            shutil.rmtree(run)


def run(args, export, report):
    # Never traverse a caller's other outputs. Only our own marked runs live here.
    if args.stage not in export["verification"]["stages"] or not args.stage.removeprefix("pa").isdecimal():
        raise ValueError("unknown assignment")
    base = (args.work / args.stage / args.mode).resolve()
    base.mkdir(parents=True, exist_ok=True)
    with (base / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        work = base / f"run-{time.time_ns()}"
        work.mkdir()
        (work / ".verification-run").write_text(str(work))
        report["evidence"] = str(work)
        retire_runs(base, work)
        try:
            verify(args, export, work, report)
        except (*INVALID, subprocess.SubprocessError) as error:
            report["error"] = str(error)
        report["exit_status"] = 0 if report["passed"] else 1
        publish(work / "verification.json", report)
        retire_runs(base, work)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage")
    parser.add_argument("--mode", choices=("progress", "ordinary", "full"), default="progress")
    parser.add_argument("--gate")
    parser.add_argument("--case", action="append", default=[])
    parser.add_argument("--family", action="append", default=[])
    parser.add_argument("--app", type=Path)
    parser.add_argument("--artifact", choices=("object", "lowir"), default="object")
    parser.add_argument("--force-rebuild", action="store_true")
    parser.add_argument("--jobs", type=int)
    parser.add_argument("--json-out", type=Path)
    parser.add_argument("--work", "--evidence-root", type=Path, default=ROOT / "obj/verification",
                        help="parent for bounded per-assignment reports and diagnostics")
    args = parser.parse_args()
    report = {"schema": 1, "stage": args.stage, "mode": args.mode, "gates": [],
              "passed": False, "accepted": False, "evidence": None}
    if args.json_out:
        publish(args.json_out, {**report, "state": "running"})
    try:
        if args.jobs is None:
            args.jobs = 4 if args.stage == "pa37" else 2
        if args.jobs < 1:
            raise ValueError("--jobs must be positive")
        run(args, json.loads((ROOT / "export.json").read_bytes()), report)
    except (*INVALID, subprocess.SubprocessError) as error:
        report["error"] = str(error)
    report["exit_status"] = 0 if report["passed"] else 1
    if args.json_out:
        publish(args.json_out, report)
    print(json.dumps(report))
    return report["exit_status"]


if __name__ == "__main__":
    sys.exit(main())
