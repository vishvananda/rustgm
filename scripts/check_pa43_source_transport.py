#!/usr/bin/env python3
"""Exercise the separate-crate async oracle and the version-fourteen export boundary."""
import argparse
import json
from pathlib import Path

from check_source_artifact_clients import assemble_provider
from check_source_nominal_transport import FIXTURES, ROOT, RUSTGM
from crate_qualification import Check, sha

FIXTURE = ROOT / "pa43/tests/spec/source-generated-transport"
ROLES = FIXTURES / "source-async-drop-transport"


def oracle(check, rustc, provider, consumer, expected):
    common = [rustc, "--edition=2024", "-Cpanic=abort"]
    metadata = check.folder / "libbase.rlib"
    program = check.folder / "consumer"
    check.run("provider", [*common, "--crate-type=rlib", "--crate-name", "base",
                           "-o", metadata, provider], timeout=30)
    check.run("consumer", [*common, "--extern", f"base={metadata}", "-o", program, consumer],
              timeout=30)
    observed = check.run("poll", [program], timeout=10)
    if observed.stdout != expected or observed.stderr:
        raise ValueError(f"separate compiled oracle produced {observed.stdout!r}, {observed.stderr!r}")


def legacy(check, provider, expected):
    roles = json.loads((ROLES / "outcomes.json").read_text())
    root = assemble_provider(check, ROLES, roles)
    root.write_bytes(root.read_bytes() + b"\n" + provider.read_bytes())
    packet = check.folder / "base.rgcrate"
    lowir = check.folder / "base.lowir"
    result = check.run("export", [
        check.app, *RUSTGM, "--crate-type=lib", "--crate-name", "base",
        "--crate-disambiguator", "pa43_generated", "--source-core", "base@pa43_generated",
        "--source-profile", "module-body-operations-v14",
        "--metadata-output", packet, "-o", lowir, root,
    ], 1, [expected], timeout=30)
    if packet.exists() or result.stdout or (lowir.exists() and lowir.stat().st_size):
        raise ValueError("version fourteen published part of a generated future artifact")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--rustc", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    outcome = json.loads((FIXTURE / "outcomes.json").read_text())
    provider, consumer = (FIXTURE / outcome[key] for key in ("provider", "consumer"))
    for path in (provider, consumer):
        if sha(path) != outcome["sha256"][path.name]:
            raise ValueError(f"source-transport fixture source changed: {path}")
    oracle(Check(args.app, args.out / "rustc"), args.rustc.resolve(strict=True),
           provider, consumer, outcome["stdout"].encode())
    legacy(Check(args.app, args.out / "v14"), provider, outcome["legacy_diagnostic"])
    print("Separate-crate Rust oracle passed and v14 refused the generated body")


if __name__ == "__main__":
    main()
