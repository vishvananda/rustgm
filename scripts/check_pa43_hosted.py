#!/usr/bin/env python3
"""Compare PA43 polling over the original hosted standard library."""
import argparse
from pathlib import Path
import subprocess
import sys
import time

from check_hosted_fixture import qualify
from course import ROOT


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "obj/pa43-hosted-async" / str(time.time_ns()))
    args = parser.parse_args()
    try:
        qualify(args.app, ROOT / "pa43/tests/hosted-async.json", args.out)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: PA43 hosted async: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
