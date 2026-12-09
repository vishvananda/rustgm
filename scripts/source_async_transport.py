"""Separate provider/client execution of typed generated-body metadata."""
from pathlib import Path

import backend


ROOT = Path(__file__).resolve().parents[1]
FOUNDATION = "pa31/tests/spec/source-enum-role-transport/provider.rs"
ASYNC_ROLES = "pa31/tests/spec/source-async-drop-transport/provider.rs"
PREFIX_FILES = (FOUNDATION, ASYNC_ROLES)
RUSTGM = ["--emit-lowir", "--edition=2024", "--cap-lints=allow"]


def async_prefix():
    # The isolated source fixture supplies only declaration identities. Full
    # hosted checks use the original sysroot and do not use this reduction.
    parts = [b"#![feature(auto_traits,fundamental)]\n"]
    for path, marker in ((FOUNDATION, b'#[lang="tuple_trait"]'),
                         (ASYNC_ROLES, b'#[lang = "async_drop"]')):
        prefix, found, _ = (ROOT / path).read_bytes().partition(marker)
        if not found:
            raise ValueError(f"{path}: missing declared async source boundary")
        parts.append(prefix)
    return b"".join(parts)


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
