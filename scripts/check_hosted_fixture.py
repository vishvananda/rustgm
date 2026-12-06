#!/usr/bin/env python3
"""Compare an assignment's executable with pinned Rust over original std."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import time

from course import ROOT, check_relative_path
from crate_qualification import Check, sha
import host_tools


def require_cpu_features(required):
    if not required:
        return
    cpu = Path("/proc/cpuinfo").read_text()
    flags = [set(line.partition(":")[2].split())
             for line in cpu.splitlines() if line.partition(":")[0].strip() == "flags"]
    missing = set(required) - (set.intersection(*flags) if flags else set())
    if missing:
        raise ValueError(f"execution requires CPU features {', '.join(sorted(missing))}")


def qualify(app, manifest, out):
    tests = manifest.parent
    name = f"{tests.parent.name}-{manifest.stem}"
    plan = json.loads(manifest.read_text())
    target, edition, panic = plan["target"], plan["edition"], plan["panic_strategy"]
    if (plan["schema"], target, edition, panic) != (1, "x86_64-unknown-linux-gnu", "2024", "abort"):
        raise ValueError(f"unrecognized hosted profile in {manifest}")
    path = plan["source"]
    check_relative_path(path, name)
    source = (tests / path).resolve(strict=True)
    if not source.is_relative_to(tests) or sha(source) != plan["source_sha256"]:
        raise ValueError(f"hosted source changed: {path}")
    require_cpu_features(plan.get("required_cpu_features", []))

    check = Check(app, out)
    oracle = check.folder / "oracle"
    bootstrap = {"RUSTC_BOOTSTRAP": "1"} if plan.get("rustc_bootstrap") else None
    check.run("rustc", ["rustc", f"--edition={edition}", f"--target={target}", f"-Cpanic={panic}",
                        "-Coverflow-checks=yes", "-Cdebug-assertions=off", source, "-o", oracle],
              timeout=30, environment=bootstrap)
    expected = plan["stdout"].encode()
    compare(check, "rustc-run", oracle, expected)

    guests = [{"name": "app", "edition": edition, "path": "main.rs", "cfg": []}]
    result = host_tools.build(name, guests, {"main.rs": source}, check.app,
                              cache=check.folder / "cache", timeout=300, optimization=0,
                              panic_strategy=panic)
    compare(check, "rustgm-run", result["executable"]["path"], expected)
    print(f"PASS: {name} matches pinned Rust over original std. Evidence {check.folder}")


def compare(check, name, program, expected):
    result = check.run(name, [program], timeout=10)
    if result.stdout != expected or result.stderr:
        raise ValueError(f"{name} produced stdout {result.stdout!r} and stderr {result.stderr!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "obj/hosted-fixtures" / str(time.time_ns()))
    args = parser.parse_args()
    try:
        qualify(args.app, args.manifest.resolve(strict=True), args.out)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: hosted fixture: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
