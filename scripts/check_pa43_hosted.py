#!/usr/bin/env python3
"""Compare PA43 polling over the original hosted standard library."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import time

from course import ROOT, check_relative_path
from crate_qualification import Check, sha
import host_tools


def qualify(app, out):
    tests = ROOT / "pa43/tests"
    plan = json.loads((tests / "hosted-async.json").read_text())
    target, edition, panic = plan["target"], plan["edition"], plan["panic_strategy"]
    if (plan["schema"], target, edition, panic) != (1, "x86_64-unknown-linux-gnu", "2024", "abort"):
        raise ValueError("unrecognized PA43 hosted profile")
    path = plan["source"]
    check_relative_path(path, "pa43")
    source = (tests / path).resolve(strict=True)
    if not source.is_relative_to(tests) or sha(source) != plan["source_sha256"]:
        raise ValueError(f"hosted async source changed: {path}")

    check = Check(app, out)
    oracle = check.folder / "oracle"
    bootstrap = {"RUSTC_BOOTSTRAP": "1"} if plan.get("rustc_bootstrap") else None
    check.run("rustc", ["rustc", f"--edition={edition}", "--target", target, f"-Cpanic={panic}",
                        "-Coverflow-checks=yes", "-Cdebug-assertions=off", source, "-o", oracle],
              timeout=30, environment=bootstrap)
    expected = plan["stdout"].encode()
    compare(check, "rustc-run", oracle, expected)

    guests = [{"name": "app", "edition": edition, "path": "main.rs", "cfg": []}]
    result = host_tools.build("pa43-hosted-future", guests, {"main.rs": source}, check.app,
                              cache=check.folder / "cache", timeout=300, optimization=0,
                              panic_strategy=panic)
    compare(check, "rustgm-run", result["executable"]["path"], expected)
    print(f"PASS: PA43: future polls and manual coroutine resumes match pinned Rust over original std. Evidence {check.folder}")


def compare(check, name, program, expected):
    result = check.run(name, [program], timeout=10)
    if result.stdout != expected or result.stderr:
        raise ValueError(f"{name} produced stdout {result.stdout!r} and stderr {result.stderr!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "obj/pa43-hosted-async" / str(time.time_ns()))
    args = parser.parse_args()
    try:
        qualify(args.app, args.out)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: PA43 hosted async: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
