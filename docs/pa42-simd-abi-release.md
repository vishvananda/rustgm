# PA42 simd-abi component

The [course manifest](../pa42/tests/units/simd-abi.json) contains 19 Linux
x86-64 cases for Rust 1.98.0 in edition 2024. The 18 typed cases cover nominal
one-array SIMD declarations, feature gates, cfg selection and foreign
signatures. Their independent Rust checks use metadata emission.

The native case passes four `f32`, two `f64` and two `i64` lanes across C
calls, with an additional Rust-ABI copy of the `f32` lanes. The C observer
prints the returned values in lane order. Both compilers produce the
declared executable output.

## Deferred cases

`layout-family.rs`, `align-corrected.rs`, `generic-bool.rs` and
`generic-scalar-demand.rs` depend on library layout calls in their original
contexts. `generic-aggregate.rs`, `wide-pointer.rs` and
`generic-product-demand.rs` need independent layout-demand controls for their
archived predictions. These cases remain in the PA42 fixture inventory.
Wider C ABI, additional lane families and representation transport belong
to `target-closure`.
