#!/usr/bin/env python3
"""Execute nested generic offsets in separately compiled native and const consumers."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

import backend
from check_caller_location_forwarding import pinned
from check_source_constants import COMMON, provider_source
from crate_qualification import Check

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "pa31/tests/spec/source-offset-of/transport"
IDENTITY = "base@nested_offsets"
OPTIONS = [*COMMON, "--emit-lowir", "--cap-lints=allow", "--crate-disambiguator", "nested_offsets"]


def qualify(args):
    contract = json.loads((FIXTURE / "outcomes.json").read_text())
    for name, expected in contract["sha256"].items():
        if sha256((FIXTURE / name).read_bytes()).hexdigest() != expected:
            raise ValueError(f"changed nested offset fixture: {name}")
    foundation = (ROOT / contract["foundation"]).read_bytes()
    prefix, marker, _ = foundation.partition(contract["prefix_marker"].encode())
    if not marker or sha256(prefix).hexdigest() != contract["prefix_sha256"]:
        raise ValueError("changed original offset_of producer")
    check = Check(args.app or args.rustc, args.out)
    source = provider_source(check.folder, FIXTURE, contract)
    client = FIXTURE / contract["client"]
    observer = check.folder / "observer.o"
    check.run("cc-observer", ["cc", "-c", FIXTURE / contract["observer"], "-o", observer])
    expected = contract["stdout"].encode()
    pinned(check, args.rustc, source, client, observer, expected)
    if args.app is None:
        return
    artifact = check.folder / "base.rgcrate"
    provider, lowered = (check.folder / f"{unit}.lowir" for unit in ("provider", "client"))
    check.run("provider", [check.app, *OPTIONS, "--crate-name", "base", "--source-core", IDENTITY,
                          "--source-profile", "module-checked-calls-v17", "--metadata-output",
                          artifact, "-o", provider, source])
    check.run("client", [check.app, *OPTIONS, "--crate-name", "client", "--source-client",
                        IDENTITY, "--extern", f"base={artifact}", "-o", lowered, client])
    program = check.folder / "observation"
    backend.build_many([provider, lowered], program, native_objects=[observer])
    if check.run("observe", [program]).stdout != expected:
        raise ValueError("fresh source clients changed nested generic offsets")
    print(expected.decode(), end="")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc", type=Path, required=True)
    parser.add_argument("--app", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    qualify(parser.parse_args())


if __name__ == "__main__":
    main()
