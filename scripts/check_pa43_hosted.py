#!/usr/bin/env python3
"""Compare PA43 futures and generators over the original standard library."""
import argparse
from collections import defaultdict
from pathlib import Path
import subprocess
import sys
import time

from check_hosted_fixture import fixture, qualify_batch
from course import ROOT


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "obj/pa43-hosted-async" / str(time.time_ns()))
    args = parser.parse_args()
    try:
        directory = ROOT / "pa43/tests"
        batches = defaultdict(list)
        for manifest in sorted(directory.glob("hosted-*.json")):
            _, plan, _ = fixture(manifest)
            batches[plan["panic_strategy"]].append(manifest)
        if not batches:
            raise ValueError("no PA43 hosted fixtures")
        for panic, manifests in sorted(batches.items()):
            print(f"PA43 hosted {panic} profile: {len(manifests)} fixtures", flush=True)
            qualify_batch(args.app, manifests, args.out / panic)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: PA43 hosted fixtures: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
