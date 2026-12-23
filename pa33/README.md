# RustGM Programming Assignment 33 — Allocator and alloc bootstrap

Run `make -C pa33 test` to grade the original Rust 1.98.0 `alloc` crate in
strict mode (zero bring-up records) across all 14 `no_std` consumers
(`pa33/tests/alloc-consumer-outcomes.json`), including leak-tracking
`#[global_allocator]` verification and deterministic LowIR reproducibility.
A separate case compiles a program that links `alloc` without a provider
and checks that compilation fails before native linking.

Build the original Rust 1.98.0 `alloc` crate against the
[`core` artifact from PA32](../pa32/README.md). Use the same pinned source
revision and target configuration. Compile every selected target Rust
dependency with RustGM.

Compare [the constant destruction cases](tests/spec/const-destruction/cases.json)
using the original `alloc`. A constant function can return its vector.
Dropping the vector at the function exit requires permission in the client.
Repeat inside a generic inline constant with and without `forget`.

## Allocator boundary

Connect the library to an explicitly selected native allocator provider.
Implement the compiler's allocator hooks and check size, alignment, allocation,
zeroed allocation, reallocation, deallocation, and allocation failure.
Preserve ownership through allocation and cleanup.

Record `#![needs_allocator]` on the crate that declares it. Allow later crates
in the graph to supply a `#[global_allocator]` or the default library allocator.
When the final program still needs an allocator and has neither provider,
return exit 1 with a diagnostic containing `no global memory allocator found`.
The negative case must reach this check while compiling the original `alloc`
sources.

Use [PA30](../pa30/README.md) to validate the native ABI at the provider
boundary. The pinned source requires compiler-generated `__rust_*` shims
with Rust ABI, typed `Alignment` and `NonNull` arguments, and an
out-of-memory handler. Keep this interface distinct from the provider's C
functions. Container algorithms, methods, and trait implementations come
from the original library source.

## Tool surface

Produce `alloc` metadata and native objects with the same crate-build
interfaces as PA32. Link complete consumers with the built `core` and
`alloc` objects and the declared allocator provider.

## Check your implementation

Run consumers of the original `Box`, `Vec`, `String`, and collections.
Exercise growth, zero-sized elements, iteration, moved values, destruction,
and allocation failure. In [caller-lifetime-collect](tests/spec/alloc-consumers/caller-lifetime-collect.rs),
the annotated vector supplies the type argument of a constructor inside
`map`. The constructed value borrows the caller's evaluator across calls
of the closure. Its lifetime must remain distinct from any borrow of the
current element.

The `Box` consumer implements `IntoIterator` for
`Box<Values<T>>`, as indexmap does for its boxed slice. Like `Pin`, `Box` is
fundamental, so alloc's `Iterator for Box<I, A>` can apply only if this
crate makes `Values<T>` an `Iterator`. The implementation does not overlap
core's `impl<I: Iterator> IntoIterator for I`. Complete the full library
build and execute the linked consumers. Then run the allocation-dependent
graph in [PA37](../pa37/README.md).
