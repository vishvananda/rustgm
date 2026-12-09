#!/usr/bin/env python3
"""Run a fresh native client of an imported checked, borrowed async body."""
import argparse
import json
from pathlib import Path

from source_async_transport import native, oracle
from crate_qualification import Check, sha


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "pa44/tests/spec/source-borrowed-transport"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--rustc", type=Path, help="override the pinned rustc on PATH")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    outcome = json.loads((FIXTURE / "outcomes.json").read_text())
    for name, expected in outcome["sha256"].items():
        if sha(FIXTURE / name) != expected:
            raise ValueError(f"source-transport fixture changed: {name}")
    expected = outcome["stdout"].encode()
    provider, client, observer = (FIXTURE / outcome[key] for key in
                                  ("provider", "consumer", "observer"))
    rustc = args.rustc.resolve(strict=True) if args.rustc else "rustc"
    oracle(Check(args.app, args.out / "rustc"), rustc,
           provider, client, expected, ("--cfg", "rustc_oracle"))
    native(Check(args.app, args.out / "v16"), provider, client, observer, expected)
    print("The fresh native client and pinned Rust both resumed and cancelled the imported loan")


if __name__ == "__main__":
    main()
