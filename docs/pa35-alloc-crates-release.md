# PA35 `alloc-crates` release

## Scope

Releases the `alloc-crates` unit of PA35 over unmodified original upstream
sources for `itoa 1.0.18`, `memchr 2.7.6`, `zmij 1.0.23`,
`serde_core 1.0.228`, and `serde_json 1.0.151` (`alloc` feature, no `std`) on
original pinned `core` and `alloc` (`Rust 1.98.0`, `x86_64-unknown-linux-gnu`,
`panic=abort`). All three build scripts (`zmij/build.rs`, `serde_core/build.rs`,
`serde_json/build.rs`) are compiled and executed by RustGM through
`scripts/host_tools.py` over the recorded `std` graph.

## Independent qualification

- Candidate commit: `2c92bb58e` (`work/pa45`)
- Candidate release CLI SHA-256: `d8203b951d080b2b8692c88d79150c4f323dac85ad4b957ed3d1d40f4c548205`
- Suite definition: [`pa35/tests/suite.json`](../pa35/tests/suite.json) (`alloc-crates` group)
- Outcomes manifest: [`pa35/tests/alloc-crates-consumer-outcomes.json`](../pa35/tests/alloc-crates-consumer-outcomes.json)
- Build scripts compiled by RustGM:
  - `zmij/build.rs` (`executable_sha256: 6cd86a8dc35ef0ed1dade9553e7d93453cb2d605b40599f574807a95dce99336`)
  - `serde_core/build.rs` (`executable_sha256: 54fea6c268a8b310806145a7ad6a3dae0f4d4e45e7532068c66479b0e35648eb`)
  - `serde_json/build.rs` (`executable_sha256: 9b9992b202d1fd903de7151c01f8f9e6d5ebfd7fde0e55b6f8efacf56d3394c0`, emitting `fast_arithmetic="64"`)
- Consumers (4/4 pass, 3 native repeats each matching pinned `rustc` stdout SHA-256):
  - `json-parse-serialize`: PASS (`11.84s`, LowIR SHA-256 `b814b85100be7a62ec6546a4e3ef6a8f828ad0b4527df6c1be3157ae4f96dc6e`)
  - `json-numbers-strings`: PASS (`11.69s`, LowIR SHA-256 `79dc75790bb9f77f638b6c337df2bddade9bba728be5e63b449a6f8c1c6cab51`)
  - `json-errors-depth`: PASS (`11.74s`)
  - `json-roundtrip`: PASS (`11.59s`)
- Reproducibility (`json-parse-serialize` independent repeat): PASS (byte-identical LowIR SHA-256 `b814b85100be7a62ec6546a4e3ef6a8f828ad0b4527df6c1be3157ae4f96dc6e`).
- Combined PA35 qualification (`grade_consumers.py pa35`, all 3 groups): **12/12 consumers + 3/3 reproducibility checks PASS in 116.3s**.

## Compiler gaps closed during qualification

- Multi-crate cross-guest `#[rustc_legacy_const_generics]` positional const
  argument rewriting (`dev/src/resolve/guests.rs`,
  `dev/src/resolve/bodies/positional_const_arguments.rs`) needed for `zmij`'s
  `core::arch::x86_64` SIMD intrinsics.
- Identity scalar casts `bool as bool` and `char as char` (`Cast::Identity`,
  with PA11 regression fixture `pa11/tests/spec/casts/bool-char-identity.rs`)
  needed for `serde_json/src/value/partial_eq.rs`.
- Value-level drop refinement during static promotion
  (`dev/src/sema/constants/values/inert_drops.rs`, `dev/src/body/promote.rs`,
  with PA17 regression fixtures
  `pa17/tests/spec/constants/promoted-drop-free-variant.rs` and
  `pa17/tests/spec/constants/reject-promoted-active-drop-variant.rs`) and
  associated-constant deferral in generic closures (`dev/src/body/promote/values.rs`)
  needed for `serde_json`'s `impl Default for &Value`.
