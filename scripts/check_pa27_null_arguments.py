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


def validate(app, rustc, out):
    plan = json.loads(MANIFEST.read_text())
    source = MANIFEST.parent / plan["source"]
    if plan["schema"] != 1 or hashlib.sha256(source.read_bytes()).hexdigest() != plan["source_sha256"]:
        raise ValueError("null-argument fixture source or profile changed")
    out.mkdir(parents=True, exist_ok=False)
    failures = []
    for case in plan["cases"]:
        name, expected = case["cfg"], case["exit_status"]
        config = ["--edition=2024", "--crate-name", "probe", "--cfg", name]
        if "cap_lints" in case:
            config += [f"--cap-lints={case['cap_lints']}"]
        oracle_status, oracle = run(
            [rustc, *config, "--cfg", "rustc_oracle", "--crate-type", "lib",
             "--emit", "metadata", "--error-format=json", "-o", out / f"{name}.rmeta", source],
            out / f"{name}.rustc.stderr")
        candidate_status, candidate = run(
            [app, *config, "--emit-types", "--source-core", "probe@pa27_null_arguments",
             "--crate-disambiguator", "pa27_null_arguments", source],
            out / f"{name}.rustgm.stderr")
        records = [json.loads(line) for line in oracle.splitlines()]
        actual = {(row["code"]["code"], row["level"]) for row in records if row.get("code")}
        lint = "invalid_null_arguments"
        code = case.get("rustc_code")
        warning = (lint, "warning") in actual or (lint, "error") in actual
        if (oracle_status != expected or candidate_status != expected
                or (code is not None and (code, "error" if expected else "warning") not in actual)
                or (code is None and warning)
                or ("unfulfilled_lint_expectations", "warning") in actual
                or "unfulfilled_lint_expectations" in candidate
                or (case["diagnostic"] not in candidate if "diagnostic" in case else lint in candidate)):
            failures.append(f"{name}: rustc {oracle_status} {sorted(actual)}, RustGM {candidate_status}\n{candidate}")
        else:
            print(f"PASS: {name}", flush=True)
    if failures:
        raise ValueError("\n".join(failures))
    print(f"{len(plan['cases'])} runtime null-argument outcomes match pinned Rust")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    try:
        validate(args.app.resolve(strict=True), args.rustc, args.out.resolve())
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
