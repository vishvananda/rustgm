# RustGM maintainer handoff

The [assignment order](docs/assignment-order.md) maps the v2 and v3 releases
to the current course. PA35 builds std, PA36 builds scripts, PA37 compiles
upstream crates and PA38 builds macro hosts. [PA45](pa45/README.md)
owns Cargo and the installed compiler. [PA46](pa46/README.md) owns
frontend acceptance and the only graded self-host. Use `make bootstrap`
for a short diagnostic run and `make inception` for the complete gate.
[Testing and references](TESTING_AND_REFERENCES.md) covers how to
declare outcomes and compare them with pinned Rust.

Use `make toolchain` to install a matching compiler and sysroot.
Rebuild dependent crates after changing the calling convention.
The [backend pin](backend.lock.json) selects urustc v0.15.8, ABI 6.

For a compiler regression, reduce the failing Cargo unit, check the
outcomes with pinned Rust and add the smallest example to the earliest
assignment that owns all its features. Register examples that need an
installed sysroot in [the hosted suite](pa45/hosted/regressions.json).
Check the original unit again before closing the regression.

Keep assignment revisions separate from the released suite. Compare
each proposed reference change to the course contract and an independent
result. Check the prerequisites of moved tests before updating their
manifests or regenerating references.
