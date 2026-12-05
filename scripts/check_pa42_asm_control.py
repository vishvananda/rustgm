#!/usr/bin/env python3
"""Qualify raw templates, discarded writes and nonreturning PA42 effects."""
import argparse
import json
from pathlib import Path
import re

import backend
from check_source_artifact_clients import check_instructions
from check_source_nominal_transport import ROOT, RUSTGM, source_prefix
from crate_qualification import Check

SPEC = ROOT / "pa42/tests/spec/asm-native"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--rustc", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    check = Check(args.app, args.out)
    contract = json.loads((SPEC / "control.json").read_text())
    prefix, body, entry = contract["inputs"]
    source = check.folder / "control.rs"
    source.write_bytes(source_prefix(SPEC / prefix, contract["source_prefix_marker"])
                       + (SPEC / body).read_bytes())
    oracle = check.folder / "rustc.o"
    check.run("rustc", [args.rustc.resolve(strict=True), "--edition=2024", "--crate-type=lib",
                        "--target", contract["target"], "--cap-lints=allow", "-Cpanic=abort",
                        "--emit=obj", "-o", oracle, source],
              timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
    independent = check.folder / "pinned"
    check.run("rustc-link", ["cc", "-o", independent, SPEC / entry, oracle], timeout=15)
    lowir = check.folder / "control.lowir"
    check.run("rustgm", [check.app, *RUSTGM, "--source-core", "control@asm_native",
                         "--crate-name", "control", "--crate-disambiguator", "asm_native",
                         "-o", lowir, source], timeout=30)
    text = lowir.read_text()
    if any(part not in text for part in contract["required_lowir"]):
        raise ValueError("the native assembly control lost a retained LowIR effect")
    syscall = re.search(r'^assembly (@asm\d+) intel readwrite 33[^\n]*\{\n'
                        r'(?:(?!^assembly ).)*^  text "syscall"\n\}',
                        text, re.MULTILINE | re.DOTALL)
    if not syscall or not re.search(rf"^    asm {syscall[1]}\([^\n]*\)\n    unreachable$",
                                   text, re.MULTILINE):
        raise ValueError("the native syscall lost its unreachable terminator")
    candidate = check.folder / "observe"
    backend.build_objects([lowir], candidate)
    check_instructions(check, candidate.with_suffix(".unit-0.o"), contract["required_instructions"])
    for name, executable in [("rustc-execute", independent), ("rustgm-execute", candidate)]:
        run = check.run(name, [executable], contract["status"], timeout=15)
        if run.stdout != contract["stdout"].encode() or run.stderr:
            raise ValueError(f"{name} wrote {run.stdout!r} and {run.stderr!r}")
    print(f"PASS: raw, discarded and nonreturning assembly match exit {contract['status']}")


if __name__ == "__main__":
    main()
