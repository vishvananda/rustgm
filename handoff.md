# RustGM maintainer handoff

PA46 completes the [assignment sequence](ROADMAP.md). Its
[release record](docs/pa46-cargo-builds-release.md) describes the Cargo
interface, the offline graphs and the commands for checking them.
[Testing and references](TESTING_AND_REFERENCES.md) covers how to
declare outcomes and compare them with pinned Rust.

Use `make toolchain` to install a matching compiler and sysroot.
Rebuild dependent crates after changing the calling convention.
The [backend pin](backend.lock.json) selects urustc v0.15.5, ABI 6.

For a compiler regression, reduce the failing Cargo unit, check the
outcomes with pinned Rust and add the smallest example to the earliest
assignment that owns all its features. Register examples that need an
installed sysroot in [the hosted suite](pa46/hosted/regressions.json).
Check the original unit again before closing the regression.

Keep assignment revisions separate from the released suite. Compare
each proposed reference change to the course contract and an independent
result. Check the prerequisites of moved tests before updating their
manifests or regenerating references.
