#!/usr/bin/env python3
"""Compare PA43 futures and generators over the original standard library."""
import argparse
from pathlib import Path
import subprocess
import sys
import time

from check_hosted_fixture import qualify_batch
from course import ROOT


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "obj/pa43-hosted-async" / str(time.time_ns()))
    args = parser.parse_args()
    fixtures = (
        "hosted-async",
        "hosted-async-field-captures",
        "hosted-async-arguments",
        "hosted-wide-state",
        "hosted-generator-captures",
        "hosted-generator-storage",
        "hosted-generator-field-captures",
        "hosted-generated-coroutine",
        "hosted-coroutine-field-captures",
        "hosted-generic-resumables",
        "hosted-nested-resumables",
    )
    try:
        qualify_batch(args.app, (ROOT / "pa43/tests" / f"{fixture}.json" for fixture in fixtures),
                      args.out)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: PA43 hosted fixtures: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
