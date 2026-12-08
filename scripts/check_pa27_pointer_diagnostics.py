#!/usr/bin/env python3
"""Compare PA27 runtime pointer diagnostics without executing an invalid program."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "pa27/tests/runtime-null-arguments.json"


def run(command, stderr):
    result = subprocess.run(command, env={**os.environ, "RUSTC_BOOTSTRAP": "1"},
                            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                            cwd=ROOT, timeout=20, check=False)
    stderr.write_bytes(result.stderr)
    return result.returncode, result.stderr.decode()


def case_outcome(rustc, app, out, source, lint, source_core, case):
    name, expected = case["cfg"], case["exit_status"]
    config = ["--edition=2024", "--crate-name", "probe", "--cfg", name]
    if "cap_lints" in case:
        config += [f"--cap-lints={case['cap_lints']}"]
    oracle_status, oracle = run(
        [rustc, *config, "--cfg", "rustc_oracle", "--crate-type", "lib",
         "--emit", "metadata", "--error-format=json", "-o", out / f"{name}.rmeta", source],
        out / f"{name}.rustc.stderr")
    records = [json.loads(line) for line in oracle.splitlines()]
    actual = {(row["code"]["code"], row["level"]) for row in records if row.get("code")}
    wanted = case.get("rustc_code")
    severity = "error" if expected else "warning"
    oracle_failed = (
        oracle_status != expected
        or (wanted is not None and (wanted, severity) not in actual)
        or (wanted is None and any(code == lint for code, _ in actual))
        or ("unfulfilled_lint_expectations", "warning") in actual
    )
    if oracle_failed:
        return f"pinned Rust: {oracle_status}, {sorted(actual)}"
    if app is None:
        return None
    provider = (["--source-core", f"probe@{source_core}", "--crate-disambiguator", source_core]
                if source_core else [])
    candidate_status, candidate = run(
        [app, *config, "--emit-types", *provider, source], out / f"{name}.rustgm.stderr")
    if (candidate_status != expected or "unfulfilled_lint_expectations" in candidate
            or (case["diagnostic"] not in candidate if "diagnostic" in case else lint in candidate)):
        return f"RustGM: {candidate_status}\n{candidate}"
    return None


def validate(app, rustc, out, manifest):
    plan = json.loads(manifest.read_text())
    if plan["schema"] == 1 and manifest == MANIFEST:
        lint = "invalid_null_arguments"
        inputs = [{**plan, "source_core": "pa27_null_arguments"}]
    elif plan["schema"] == 2:
        lint, inputs = plan["lint"], plan["inputs"]
    else:
        raise ValueError("unsupported runtime pointer diagnostic manifest")
    out.mkdir(parents=True, exist_ok=False)
    failures, tested = [], 0
    for profile in inputs:
        source = manifest.parent / profile["source"]
        if hashlib.sha256(source.read_bytes()).hexdigest() != profile["source_sha256"]:
            raise ValueError(f"fixture source changed: {source}")
        profile_out = out / source.stem
        profile_out.mkdir()
        for case in profile["cases"]:
            tested += 1
            name = f"{source.stem}/{case['cfg']}"
            failure = case_outcome(rustc, app, profile_out, source, lint, profile.get("source_core"), case)
            if failure is not None:
                failures.append(f"{name}: {failure}")
            else:
                print(f"PASS: {name}", flush=True)
    if failures:
        raise ValueError("\n".join(failures))
    print(f"{tested} {lint} outcomes match pinned Rust")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--app", type=Path)
    mode.add_argument("--oracle-only", action="store_true")
    parser.add_argument("--manifest", type=Path, default=MANIFEST)
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    try:
        app = args.app.resolve(strict=True) if args.app else None
        validate(app, args.rustc, args.out.resolve(), args.manifest.resolve(strict=True))
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
