#!/usr/bin/env python3
"""Check imported pointer diagnostics without running invalid pointer operations."""
import argparse
import json
from pathlib import Path

from crate_qualification import Check, sha


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "pa27/tests/spec/runtime-pointer-diagnostic-transport"
IDENTITY = "base@pointer_roles"
LINTS = {"invalid_null_arguments", "invalid_reference_casting"}
COMMON = ["--edition=2024", "--crate-type=lib"]


def flags(case):
    return [part for name in case["cfg"] for part in ("--cfg", name)]


def oracle(check, rustc, contract, client):
    for index, case in enumerate(contract["cases"]):
        output = check.run(
            f"rustc-{index}",
            [rustc, *COMMON, "--emit=obj", "--cfg", "rustc_oracle", "--error-format=json",
             *flags(case), "-o", check.folder / f"case-{index}.o", client],
            case["exit_status"], timeout=20,
        )
        observed = {
            (row["code"]["code"], row["level"])
            for row in map(json.loads, output.stderr.splitlines())
            if row.get("code") and row["code"]["code"] in LINTS
        }
        severity = "error" if case["exit_status"] else "warning"
        expected = {(case["rustc_code"], severity)} if "rustc_code" in case else set()
        if observed != expected:
            raise ValueError(f"rustc-{index}: expected {expected}, got {observed}")


def publish(check, fixture, contract, variant, *, wrong_shape=False):
    profile = contract["profiles"][variant]
    name = f"provider-{variant}" + ("-wrong-shape" if wrong_shape else "")
    packet = check.folder / f"{name}.rgcrate"
    check.run(
        name,
        [check.app, *COMMON, "--emit-lowir", "--crate-name", "base",
         "--crate-disambiguator", "pointer_roles", "--source-core", IDENTITY,
         "--source-profile", profile["name"], "--metadata-output", packet,
         *(["--cfg", "wrong_shape"] if wrong_shape else []),
         "-o", check.folder / f"{name}.lowir", fixture / contract["provider"]],
        int(wrong_shape),
        ("pointer diagnostic identity differs from its required callable shape",)
        if wrong_shape else (),
        timeout=45,
    )
    if wrong_shape:
        if packet.exists():
            raise ValueError("ill-shaped diagnostic binding published an artifact")
    else:
        with packet.open("rb") as contents:
            header = contents.read(15)
        if header[13:15] != profile["version"].to_bytes(2, "little"):
            raise ValueError(f"{name}: wrong artifact version")
    return packet


def consume(check, name, packet, case, client):
    expected = (case["diagnostic"],) if "diagnostic" in case else ()
    output = check.run(
        name,
        [check.app, *COMMON, "--emit-lowir", "--crate-name", "client",
         "--crate-disambiguator", "pointer_consumer", "--source-client", IDENTITY,
         "--extern", f"base={packet}", *flags(case), "-o", check.folder / f"{name}.lowir", client],
        case["exit_status"], expected, timeout=25,
    )
    if not expected and any(lint.encode() in output.stderr for lint in LINTS):
        raise ValueError(f"{name}: unexpected pointer diagnostic")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--app", type=Path)
    mode.add_argument("--oracle-only", action="store_true")
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    contract = json.loads((FIXTURE / "outcomes.json").read_text())
    if contract["schema"] != 1 or not contract["cases"]:
        raise ValueError("invalid pointer transport manifest")
    for name, expected in contract["sha256"].items():
        if sha(FIXTURE / name) != expected:
            raise ValueError(f"pointer transport fixture changed: {name}")
    client = FIXTURE / contract["client"]
    check = Check(args.app or Path("rustc"), args.out)
    oracle(check, args.rustc, contract, client)
    if args.app:
        qualified = publish(check, FIXTURE, contract, "roles")
        for index, case in enumerate(contract["cases"]):
            consume(check, f"client-{index}", qualified, case, client)
        legacy = publish(check, FIXTURE, contract, "legacy")
        consume(check, "client-legacy", legacy, contract["legacy_case"], client)
        publish(check, FIXTURE, contract, "roles", wrong_shape=True)
    print(f"{len(contract['cases'])} imported pointer outcomes match pinned Rust")


if __name__ == "__main__":
    main()
