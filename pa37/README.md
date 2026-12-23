# RustGM Programming Assignment 37 — Upstream crate acceptance

Build and execute consumers over real, unmodified upstream crates using
[PA35’s standard library](../pa35/README.md), [PA36’s build-script support](../pa36/README.md)
and the pinned CPPGM backend.

## Required upstream crate graphs

This assignment grades three unmodified upstream crate groups for the
Rust 1.98.0 Linux x86-64 panic-abort profile (including RustGM-built `build.rs`
scripts where present):

- `core-crates` (`no_std` over `core` + `compiler_builtins`):
  - `itoa` `1.0.18` (edition 2021)
  - `serde_core` `1.0.228` (edition 2021, `no-default-features`, with `build.rs`)
- `alloc-crates` (`no_std` over `core` + `alloc`):
  - `itoa` `1.0.18` (edition 2021)
  - `memchr` `2.7.6` (edition 2021, `alloc`)
  - `zmij` `1.0.23` (edition 2021, with `build.rs`)
  - `serde_core` `1.0.228` (edition 2021, `alloc`, with `build.rs`)
  - `serde_json` `1.0.151` (edition 2021, `alloc`, with `build.rs`)
- `unicode-crates` (compiler's locked dependency graph over `std`):
  - `unicode-ident` `1.0.24` (edition 2021)
  - `tinyvec_macros` `0.1.1` (edition 2018)
  - `tinyvec` `1.10.0` (edition 2018, features `alloc`, `default`, `tinyvec_macros`)
  - `unicode-normalization` `0.1.25` (edition 2018, features `default`, `std`)

Preserve exact upstream source checksums, per-crate editions, feature
selections, and target configuration without patching crate sources.

## Tool surface

Run `make setup-rust-src` once from the repository root to verify and unpack
the pinned Rust 1.98.0 library sources and all nine locked upstream crates (or
set `RUSTGM_RUST_SRC` and `RUSTGM_CRATE_CACHE` for offline replay).

Build every target crate (and its build script) in strict mode with zero
bring-up records, link through CPPGM, and verify byte-identical LowIR
reproducibility across clean builds.

## Reducing a lifetime failure in a dependency

If `serde` fails at `.map(Cow::Owned)`, reduce the call outside the vendor
tree. Give `call` the bound `F: FnOnce(A) -> B` and pass it a function item
`mk::<'a, T>` of type `fn mk<'b, U: 'b>(_: U) -> Option<&'b U>`. Compare
`call(x, mk::<'a, T>)` with a closure and a coerced function pointer. Track
the item's own early-bound lifetimes in PA15 order through normalization of
`F::Output`. Check that two distinct lifetimes stay in order and that making
the caller promise an unrelated, longer lifetime still fails.

## Grading suite

Run the grading suite from the repository root:

```sh
make -C pa37 test
```

The suite (`pa37/tests/suite.json`) compiles, links, and executes all 12
rustc-verified consumers across the three crate groups three times each in a
fresh empty directory, plus one reproducibility check per group:

- `core-crates` (`pa37/tests/core-crates-consumer-outcomes.json`):
  `itoa-integers`, `serde-core-serialize`, `serde-core-deserialize`,
  `serde-core-roundtrip`
- `alloc-crates` (`pa37/tests/alloc-crates-consumer-outcomes.json`):
  `json-parse-serialize`, `json-numbers-strings`, `json-errors-depth`,
  `json-roundtrip`
- `unicode-crates` (`pa37/tests/unicode-consumer-outcomes.json`):
  `xid`, `normalization`, `identifiers`, `small-vectors`

## Optional compiler bootstrap

Once your compiler can build its own dependencies, `make bootstrap` at
the root tries the PA1–PA24 suites with the first self-built compiler
and compares the two self-built generations. This can expose failures
in the compiler's own source. It is separate from the PA37 grade.
[PA46](../pa46/README.md) runs the complete self-hosting grade after
the Cargo and language work.
