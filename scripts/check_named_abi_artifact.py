#!/usr/bin/env python3
"""Compare named SysV callable metadata and native unwinding with pinned Rust."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

import backend
from check_caller_location_forwarding import pinned
from check_source_constants import COMMON
from crate_qualification import Check

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "pa30/tests/spec/named-sysv-artifact"


def candidate(args, check, source, client, observer, declared):
    common = [check.app, *COMMON, "--emit-lowir", "--cap-lints=allow", "--panic=unwind"]
    artifact = check.folder / "base.rgcrate"
    provider = check.folder / "provider.lowir"
    check.run("provider", [*common, "--crate-name", "base", "--crate-disambiguator", "named_sysv_artifact",
                           "--metadata-output", artifact, "-o", provider, source])
    importer = [check.app, "--edition=2024", "--emit-lowir", "--crate-type=bin", "--cap-lints=allow",
                "--panic=unwind", "--crate-name", "client", "--crate-disambiguator", "named_sysv_client"]
    lowered = check.folder / "client.lowir"
    rustgm = [*importer, "--extern", f"base={artifact}", client]
    check.run("client", [*rustgm, "-o", lowered])
    program = check.folder / "observation"
    provider_object, client_object = (check.folder / f"{name}.o" for name in ("provider", "client"))
    backend.build_object(provider, provider_object)
    backend.build_object(lowered, client_object)
    entry = check.folder / "observer-bridge.o"
    check.run("observer-bridge", ["c++", "-DRUSTGM_CLIENT_BINARY", "-c", observer, "-o", entry])
    check.run("link", ["c++", "-Wl,--wrap=main", provider_object, client_object, entry, "-lm", "-o", program])
    expected = declared["stdout"].encode()
    if check.run("observe", [program]).stdout != expected:
        raise ValueError("fresh named SysV artifact changed the native call or foreign unwind")
    seed = [args.rustc, *COMMON, "--emit=metadata", "--extern",
            f"base={check.folder / 'libbase.rlib'}", "-C", "panic=unwind", client]
    for cfg in ("wrong_c", "wrong_unwind"):
        check.run(f"rustc-{cfg}", [*seed, "--cfg", cfg, "-o", check.folder / "reject.rmeta"],
                  1, [declared["wrong_rustc"]])
        check.run(cfg, [*rustgm, "--cfg", cfg], 1, [declared["wrong_rustgm"]])
    packet = artifact.read_bytes()
    if not (packet.startswith(b"RGMETA\r\n") and packet[12] == 17):
        raise ValueError("named SysV rows omitted their ordinary metadata envelope")
    unversioned = check.folder / "unversioned.rgcrate"
    unversioned.write_bytes(packet[:12] + packet[13:])
    check.run("unversioned", [*importer, "--extern", f"base={unversioned}", client],
              1, [declared["unversioned"]])
    print(expected.decode(), end="")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc", type=Path, required=True)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    declared = json.loads((FIXTURE / "outcomes.json").read_text())
    for name, expected in declared["sha256"].items():
        if sha256((FIXTURE / name).read_bytes()).hexdigest() != expected:
            raise ValueError(f"changed named SysV fixture: {name}")
    check = Check(args.app, args.out)
    source, client = (FIXTURE / name for name in ("provider.rs", "client.rs"))
    observer = check.folder / "observer.o"
    check.run("observer", ["c++", "-c", FIXTURE / "observer.cc", "-o", observer])
    pinned(check, args.rustc, source, client, observer, declared["stdout"].encode(),
           panic="unwind", linker="c++", link_std=True)
    candidate(args, check, source, client, FIXTURE / "observer.cc", declared)


if __name__ == "__main__":
    main()
