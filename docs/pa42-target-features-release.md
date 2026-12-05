# PA42 target-features component

The [course manifest](../pa42/tests/units/target-features.json) contains
40 Linux x86-64 cases for Rust 1.98.0 in edition 2024. The 39 typed cases
cover feature gates, declaration restrictions, macro authority, calls and
pointer coercions. The remaining case calls an SSE2 function from a caller
with the same feature and passes the result to an independent C observer.
It prints `42.0` with both compilers.

The course outcomes preserve the archived predictions as historical inputs.
Both compilers accept `safe-c-abi.rs`. Both reject `gated/literal-grant.rs`
because the crate lacks the AMX feature request. The graded manifest records
those observed rules and keeps the original source bytes.

## Deferred list

`baseline-no-waiver.rs` uses a compiler-wide AVX flag in its independent Rust
probe. It remains an independent control because the course manifest supports
per-case configuration and crate names. The [source artifact controls](parallel/target-feature-rows.md)
cover feature-policy retention across a crate boundary.
