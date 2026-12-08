#!/usr/bin/env python3
"""Check separately compiled resumption and the earlier async export fence."""
import argparse
import json
from pathlib import Path

import backend
from check_source_artifact_clients import FOUNDATION, assemble_provider
from check_source_nominal_transport import FIXTURES, ROOT, RUSTGM, source_prefix
from crate_qualification import Check, sha

FIXTURE = ROOT / "pa43/tests/spec/source-generated-transport"
ROLES = FIXTURES / "source-async-drop-transport"


def oracle(check, rustc, provider, consumer, expected, cfg=(), *, environment=None):
    common = [rustc, "--edition=2024", "-Cpanic=abort", *cfg]
    metadata = check.folder / "libbase.rlib"
    program = check.folder / "consumer"
    check.run("provider", [*common, "--crate-type=rlib", "--crate-name", "base",
                           "-o", metadata, provider], timeout=30, environment=environment)
    check.run("consumer", [*common, "--extern", f"base={metadata}", "-o", program, consumer],
              timeout=30, environment=environment)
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


def async_prefix():
    roles = source_prefix(ROLES / "provider.rs", '#[lang = "async_drop"]')
    return (b"#![feature(auto_traits,fundamental)]\n"
            + source_prefix(FOUNDATION, '#[lang="tuple_trait"]') + roles)


def native(check, provider, consumer, observer, expected, *, prefix=None):
    root = check.folder / "provider.rs"
    if prefix is None:
        prefix = async_prefix()
    root.write_bytes(prefix + provider.read_bytes())
    packet = check.folder / "base.rgcrate"
    library = check.folder / "base.lowir"
    client = check.folder / "client.lowir"
    identity = "base@pa43_generated"
    common = [check.app, *RUSTGM, "--crate-type=lib", "--panic=abort"]
    check.run("provider", [*common, "--crate-name", "base", "--crate-disambiguator", "pa43_generated",
                           "--source-core", identity, "--source-profile", "module-generated-bodies-v16",
                           "--metadata-output", packet, "-o", library, root], timeout=30)
    if packet.read_bytes()[13:15] != (16).to_bytes(2, "little"):
        raise ValueError("provider did not emit a generated-body version sixteen packet")
    check.run("client", [*common, "--crate-name", "client", "--crate-disambiguator", "pa43_client",
                         "--source-client", identity, "--extern", f"base={packet}", "-o", client,
                         consumer], timeout=30)
    native_observer = check.folder / "observer.o"
    check.run("observer", ["cc", "-c", observer, "-o", native_observer], timeout=15)
    program = check.folder / "observe"
    backend.build_many([library, client], program, native_objects=[native_observer])
    observed = check.run("poll", [program], timeout=15)
    if observed.stdout != expected or observed.stderr:
        raise ValueError(f"separate native client produced {observed.stdout!r}, {observed.stderr!r}")


def resumption(check, rustc, out, fixture, feature, prefix):
    provider, client, observer = (FIXTURE / fixture[key] for key in ("provider", "consumer", "observer"))
    expected = fixture["stdout"].encode()
    oracle_provider = check.folder / "provider.rs"
    oracle_provider.write_bytes(feature + provider.read_bytes())
    oracle(check, rustc, oracle_provider, client, expected, ("--cfg", "rustc_oracle"),
           environment={"RUSTC_BOOTSTRAP": "1"})
    native(Check(check.app, out), provider, client, observer, expected, prefix=feature + prefix)


def iterator(check, rustc, out, fixture):
    foundation = source_prefix(FIXTURES / "source-iteration/native-protocol.rs", "impl Clone for u8")
    roles = (FIXTURES / "source-iteration-transport/provider.rs").read_bytes()
    prefix = (foundation + b'#[lang="freeze"] pub unsafe auto trait Freeze {}\n'
              + roles + b'\n#[lang="fused_iterator"] pub trait FusedIterator: Iterator {}\n')
    if source_index := fixture.get("source_index"):
        prefix += (FIXTURE / source_index).read_bytes()
    features = b"#![feature(gen_blocks)]\n"
    if fixture.get("owned_item"):
        features += b"#![feature(const_trait_impl)]\n"
    resumption(check, rustc, out, fixture, features, prefix)
    print("The Rust oracle and fresh native v16 client both observed the imported iterator "
          "and fused exhaustion")


def owned_future(check, rustc, out, fixture):
    resumption(check, rustc, out, fixture, b"#![feature(const_trait_impl)]\n", async_prefix())
    print("The Rust oracle and fresh native v16 client both observed owned Ready transfer")


def coroutine(check, rustc, out, fixture):
    definitions = source_prefix(FIXTURES / "source-coroutines/native.rs", "pub struct Machine")
    start = b'#[lang="coroutine_state"]'
    _, marker, protocol = definitions.partition(start)
    if marker != start:
        raise ValueError("missing the source coroutine protocol")
    feature = (b"#![feature(coroutines,stmt_expr_attributes)]\n"
               b"#![cfg_attr(rustc_oracle,feature(coroutine_trait))]\n")
    pin = b"mod pin { pub use crate::Pin; }\n"
    resumption(check, rustc, out, fixture, feature, async_prefix() + pin + marker + protocol)
    print("The Rust oracle and fresh native v16 client both observed the coroutine's "
          "initial input, saved capture, later resume input and returned value")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--rustc", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    outcome = json.loads((FIXTURE / "outcomes.json").read_text())
    provider, consumer = (FIXTURE / outcome[key] for key in ("provider", "consumer"))
    native_consumer, observer = (FIXTURE / outcome[key] for key in ("native_consumer", "observer"))
    for name, expected in outcome["sha256"].items():
        path = FIXTURE / name
        if sha(path) != expected:
            raise ValueError(f"source-transport fixture source changed: {path}")
    oracle(Check(args.app, args.out / "rustc"), args.rustc.resolve(strict=True),
           provider, consumer, outcome["stdout"].encode())
    legacy(Check(args.app, args.out / "v14"), provider, outcome["legacy_diagnostic"])
    print("Separate-crate Rust oracle passed and v14 refused the generated body")
    native(Check(args.app, args.out / "v16"), provider, native_consumer, observer,
           outcome["stdout"].encode())
    print("The fresh native v16 client polled both imported future instances")
    suspending = outcome["suspending"]
    provider, consumer, observer = (FIXTURE / suspending[key]
                                    for key in ("provider", "consumer", "observer"))
    expected = suspending["stdout"].encode()
    oracle(Check(args.app, args.out / "suspending-rustc"), args.rustc.resolve(strict=True),
           provider, consumer, expected, ("--cfg", "rustc_oracle"))
    native(Check(args.app, args.out / "suspending-v16"), provider, consumer, observer, expected)
    print("The Rust oracle and fresh native v16 client both observed Pending then Ready")
    iterator(Check(args.app, args.out / "iterator-rustc"), args.rustc.resolve(strict=True),
             args.out / "iterator-v16", outcome["iterator"])
    iterator(Check(args.app, args.out / "generic-iterator-rustc"), args.rustc.resolve(strict=True),
             args.out / "generic-iterator-v16", outcome["generic_iterator"])
    iterator(Check(args.app, args.out / "nested-iterator-rustc"), args.rustc.resolve(strict=True),
             args.out / "nested-iterator-v16", outcome["nested_iterator"])
    iterator(Check(args.app, args.out / "owned-iterator-rustc"), args.rustc.resolve(strict=True),
             args.out / "owned-iterator-v16", outcome["owned_iterator"])
    owned_future(Check(args.app, args.out / "owned-future-rustc"), args.rustc.resolve(strict=True),
                 args.out / "owned-future-v16", outcome["owned_future"])
    coroutine(Check(args.app, args.out / "coroutine-rustc"), args.rustc.resolve(strict=True),
              args.out / "coroutine-v16", outcome["coroutine"])
    coroutine(Check(args.app, args.out / "generic-coroutine-rustc"), args.rustc.resolve(strict=True),
              args.out / "generic-coroutine-v16", outcome["generic_coroutine"])


if __name__ == "__main__":
    main()
