"""Full-scope ladder evidence. Reuse only independently enumerable case reports."""
import json
import os
from pathlib import Path
import subprocess
import time

import assignment_checks as checks
from host_inputs import fingerprint
from host_process import digest
import self_host_cache as cache


def tree(folder):
    """Hash actual inputs, including symlink contents, without using Git or mtimes."""
    entries = {}
    if folder.is_dir():
        for path in folder.rglob("*"):
            if "__pycache__" in path.parts or path.suffix == ".pyc":
                continue
            if path.is_file():
                entries[str(path.relative_to(folder))] = [path.stat().st_mode, digest(path)]
            elif path.is_symlink():
                raise ValueError(f"cannot verify directory or broken link {path}")
    return fingerprint(entries)


def environment(root):
    # Give each grader the same tool and runtime settings used in its key.
    # A terminal, Make recursion, a scheduler lease or a caller's run ID must
    # neither change what the grader sees nor prevent cross-invocation reuse.
    allowed = {
        "HOME", "PATH", "USER", "LOGNAME", "SHELL", "TMPDIR", "TMP", "TEMP", "LANG", "LANGUAGE", "TZ",
        "CC", "CXX", "AR", "AS", "LD", "CFLAGS", "CXXFLAGS", "CPPFLAGS", "LDFLAGS", "LIBRARY_PATH",
        "COMPILER_PATH", "GCC_EXEC_PREFIX", "CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH",
        "GITHUB_ACTIONS", "RUSTGM_RUST_SRC", "RUSTGM_CRATE_CACHE", "RUSTGM_MIN_FREE_GIB",
        "RUSTGM_CHECK_JOBS", "RUSTFLAGS", "RUSTC", "RUSTDOC", "RUSTDOCFLAGS",
    }
    prefixes = ("LC_", "LD_", "PYTHON", "RUSTUP_", "RUST_", "RUSTC_", "CARGO_")
    settings = {k: v for k, v in os.environ.items()
                if k != "CARGO_TARGET_DIR" and (k in allowed or k.startswith(prefixes))}
    return {**settings, "PWD": str(root)}


def shared_inputs(root, compiler, scope):
    cpu = Path("/proc/cpuinfo")
    flags = sorted({line.partition(":")[2].strip() for line in cpu.read_text().splitlines()
                    if line.partition(":")[0].strip() in ("flags", "model name", "microcode")}) if cpu.is_file() else []
    pins = cache.file_hashes(root, ("export.json", "assignments.json", "reference.lock.json",
                                    "rust-toolchain.toml", "backend.lock.json", "backend.local.json",
                                    "backend.distribution.json", "assignment-plan.json"))
    return fingerprint([str(compiler), digest(compiler), scope, str(root), tree(root / "scripts"),
                        pins, cache.tools(root), environment(root), tuple(os.uname()), flags])


def evidence_key(root, command, common, stage, kind):
    inputs = {stage: tree(root / stage / "tests")}
    if kind != "text":
        # Consumers and proc macros can also read shared libraries and other
        # assignments' fixtures (e.g. PA34's build script in PA36).
        for folder in ("obj/rust-src", "obj/vendor-crates", "dev/proc-macro-server", "shared/hosted",
                       "pa34/tests", "pa36/tests", "pa38/tests", "dev/src/expand/procedural"):
            inputs[folder] = tree(root / folder)
        if override := os.environ.get("RUSTGM_RUST_SRC"):
            inputs["RUSTGM_RUST_SRC"] = tree(root / override)
    return fingerprint([common, command, inputs])


def validate_evidence(directory, root, stage, kind, app, app_sha, ids):
    path, report = checks.read_results(directory)
    checks.verify_results(root, stage, kind, report, app, app_sha, ids)
    return {"results": str(path), "sha256": digest(path), "stdout": digest(directory / "stdout"),
            "stderr": digest(directory / "stderr"), "case_count": len(ids)}


def previous(path, key, labels):
    try:
        data = json.loads(path.read_bytes())
        if (data["passed"] is True and data["scope"] == "full" and data["identity"] == key
                and [row["check"] for row in data["checks"]] == labels
                and all(row["passed"] is True and row["status"] == 0 for row in data["checks"])):
            return {row["check"]: row for row in data["checks"]}
    except cache.INVALID:
        pass
    return {}


def run(root, work, app, plan, receipt_path, *, graded, force, text_ladder=False):
    labels = [label for label, _ in plan]
    if not labels or len(set(labels)) != len(labels):
        raise ValueError("ladder must have distinct checks")
    export = root / "export.json"
    if graded and export.is_file():
        stages = json.loads(export.read_bytes())["verification"]["stages"]
        if text_ladder:
            required = [f"text:pa{i}" for i in range(1, 25)]
        else:
            owners = [s["gates"]["self-hosting"] for s in stages.values() if "self-hosting" in s["gates"]]
            if len(owners) != 1:
                raise ValueError("expected one complete self-hosting grade")
            required = owners[0]["ladder_checks"]
        if sorted(labels) != sorted(required):
            raise ValueError("ladder is missing required checks or contains unexpected ones")
    app_sha = digest(app)
    common = shared_inputs(root, app, labels)
    prior = previous(receipt_path, common, labels) if graded and not force else {}
    receipt_path.unlink(missing_ok=True)
    records = []
    base = work / (receipt_path.stem + "-evidence")
    for label, command in plan:
        kind, _, stage = label.partition(":")
        directory = base / label.replace(":", "-")
        case_gate = kind in ("text", "host-tools", "consumers", "cargo")
        if case_gate:
            command = list(command)
            command[command.index("--evidence-root") + 1] = str(directory)
            if kind == "text":
                command.append("--compact-evidence")
            ids = checks.expected(root, stage, kind)
            key = evidence_key(root, command, common, stage, kind)
            saved = prior.get(label, {})
            if saved.get("key") == key:
                try:
                    evidence = validate_evidence(directory, root, stage, kind, app, app_sha, ids)
                    if evidence == saved["evidence"]:
                        records.append({**saved, "reused": True, "seconds": 0})
                        print(f"Reused {label} ({len(ids)} verified cases)", flush=True)
                        continue
                except cache.INVALID:
                    pass
        cache.remove(directory)
        directory.mkdir(parents=True)
        started = time.monotonic()
        env = environment(root)
        if not case_gate:
            env["RUSTGM_COVERAGE_FILE"] = str(directory / "coverage.jsonl")
        result = subprocess.run(command, cwd=root, capture_output=True, env=env, check=False)
        (directory / "stdout").write_bytes(result.stdout)
        (directory / "stderr").write_bytes(result.stderr)
        lines = result.stdout.decode(errors="replace").splitlines()
        summary = next((s for s in reversed(lines) if s and (not text_ladder or s.startswith(stage + ": "))),
                       f"{label} exit {result.returncode}")
        row = {"check": label, "command": command, "passed": result.returncode == 0,
               "status": result.returncode, "summary": summary, "reused": False,
               "seconds": round(time.monotonic() - started, 2), "log": str(directory)}
        if text_ladder:
            row["stage"] = stage
        if case_gate:
            row["key"] = key
            try:
                if row["passed"]:
                    row["evidence"] = validate_evidence(directory, root, stage, kind, app, app_sha, ids)
                    if kind in ("consumers", "host-tools", "cargo"):
                        checks.retire_passed_work(directory, stage)
                else:
                    _, report = checks.read_results(directory)
                    row["failures"] = [checks.case_id(kind, item) for item in report.get("rows", report.get("cases", []))
                                       if item.get("passed") is not True]
            except cache.INVALID as error:
                row.update(passed=False, error=str(error))
        if coverage := checks.read_coverage(directory):
            row["coverage"] = coverage
            row["failures"] = [case for batch in coverage for case in batch.get("failed", [])]
        records.append(row)
        print(f"{label} {'PASS' if row['passed'] else 'FAIL'} ({row['seconds']:.2f}s) {summary}", flush=True)
        if not row["passed"]:
            print(row.get("error", result.stderr.decode(errors="replace")[-1000:]), flush=True)
    failed = [row["check"] for row in records if not row["passed"]]
    if common != shared_inputs(root, app, labels):
        raise ValueError("ladder inputs or compiler changed during verification")
    for row in records:
        kind, _, stage = row["check"].partition(":")
        if "key" in row and row["key"] != evidence_key(root, row["command"], common, stage, kind):
            raise ValueError(f"{stage} inputs changed during verification")
    receipt = {"schema": 2, "scope": "full" if graded else "progress", "identity": common,
               "stage1_binary": str(app), "stage1_sha256": app_sha, "checks": records,
               "total": len(records), "failed": failed, "passed": not failed}
    if text_ladder:
        receipt["stages"] = records
    cache.publish(receipt_path, receipt)
    if failed:
        raise ValueError(f"stage 1 failed {len(failed)} ladder checks: {', '.join(failed)}")
    return receipt
