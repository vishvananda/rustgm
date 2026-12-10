# PA35 `core-crates` release

## Scope

Releases the `core-crates` unit of PA35 over unmodified original upstream
sources for `itoa 1.0.18` and no-default-features `serde_core 1.0.228` on
original pinned `core` (`Rust 1.98.0`, `x86_64-unknown-linux-gnu`,
`panic=abort`). `serde_core/build.rs` is compiled and executed by RustGM
through `scripts/host_tools.py` over the recorded `std` graph (CPPGM's rule:
zero `rustc` compilation in the graded build).

## Independent qualification

- Candidate commit: `2c92bb58e` (`work/pa45`)
- Candidate release CLI SHA-256: `d8203b951d080b2b8692c88d79150c4f323dac85ad4b957ed3d1d40f4c548205`
- Suite definition: [`pa35/tests/suite.json`](../pa35/tests/suite.json) (`core-crates` group)
- Outcomes manifest: [`pa35/tests/core-crates-consumer-outcomes.json`](../pa35/tests/core-crates-consumer-outcomes.json)
- Build script (`serde_core/build.rs`): compiled by RustGM (`executable_sha256: 54fea6c268a8b310806145a7ad6a3dae0f4d4e45e7532068c66479b0e35648eb`), emitting `OUT_DIR` generated sources (`private/seed.rs`).
- Consumers (4/4 pass, 3 native repeats each matching pinned `rustc` stdout SHA-256):
  - `itoa-integers`: PASS (`9.03s`, LowIR SHA-256 `f6c2c9c11ba0a738cd26d64e2ab47a354a3337d67b9c9c6f9c7e73e2e80c55e7`)
  - `serde-core-serialize`: PASS (`9.03s`, LowIR SHA-256 `f5efbf4a5859a4384838e7a2283824df06b5e2522f3442b4577a3e7fb6fff0e3`)
  - `serde-core-deserialize`: PASS (`9.18s`, LowIR SHA-256 `575b1bf606896f5275805faeead6589c2696552fec783b2454e9e7a4810819ef`)
  - `serde-core-roundtrip`: PASS (`8.98s`, LowIR SHA-256 `4e339ebb16b5d72f6618947d7cccd711ce02099743c2253b54ecf3247dc62cee`)
- Reproducibility (`itoa-integers` independent repeat): PASS (byte-identical LowIR SHA-256 `f6c2c9c11ba0a738cd26d64e2ab47a354a3337d67b9c9c6f9c7e73e2e80c55e7`).

## Compiler gaps closed during qualification

- Scoped constant-declaration obligation checking in
  `dev/src/sema/bodies/finalization.rs` so subtrait associated-constant array
  lengths (`itoa`'s `Integer::Buffer`) resolve without a false cycle while
  preserving validated `const fn` impl dispatch (`core::mem::size_of`).
