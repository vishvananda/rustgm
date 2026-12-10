# RustGM Programming Assignment 45 — Frontend acceptance

Qualify the complete configured Rust 1.98.0 frontend for Linux x86-64.
Exercise combinations of language features through checked LowIR, native
execution, and cross-crate artifacts. All carried PA25–PA35 requirements
have been released in their owning assignments and are exercised together
here alongside editions, macros, ownership, unwinding, async, and full
self-hosting.

## Carried requirements

| Earlier assignment | Features to exercise here |
| --- | --- |
| PA25 | Named, generic, and associated initializers, const calls and closures, constant patterns and lengths, symbolic storage and provenance, and slice and unsized constant values |
| PA26 | Source-bound operators and iteration, question-mark and residual control flow, built-in derives, formatting, and panic hooks |
| PA27 | Constant raw accesses, typed validity over byte-backed values, interior mutation, and raw slices and reconstructed wide values |
| PA28 | The remaining intrinsic, atomic, volatile, and numeric operations, symbolic fragment transport, and actual source layout and transmute calls |
| PA29 | Complete interface and value artifacts, generic and provided bodies, source attribute policies, and proof-aware executable transport |
| PA30 | Foreign signatures, storage, arrays, and variadic metadata, opaque foreign types, and the supported representation and ABI rules |

Check combinations of these features with editions, macros, ownership,
unwinding, and async behavior from the other assignments. Include
deterministic source and debug locations and compare both information
retained in artifacts and behavior after importing them.

## Tool surface

Run the full selected crate-build and LowIR pipeline. Build original
`core`, `alloc`, `std`, and the required upstream crate graphs.
Compile each selected target Rust unit with RustGM and link it through
the pinned CPPGM backend.

## Full self-hosting

Finish the self-hosting that [PA37](../pa37/README.md) began. Your compiler
compiles every Rust crate of a graded build: target crates, the standard
library from its original sources, build scripts, and procedural-macro crates
with their dependencies. The pinned rustc builds only the stage-0 seed, serves
as a reference oracle, and supplies recorded hosted configuration. The host
links objects and supplies the C runtime, as CPPGM's host does.

- Build every stage with your compiler's declared Cargo profile. Plan the
  standard library's features and recorded build-script outputs as the
  pinned toolchain does.
- Build every Rust package of your compiler with stage 1, including the
  in-process backend bridge with its build script and C interface.
- Run every active assignment suite through stage 1, and build the PA35,
  PA36 and PA39 upstream graphs with it.
- Stage 2 must match stage 1 byte for byte.

## Check your implementation

Run the preceding assignment suites and compile and execute complete
upstream consumers. Compare repeat builds and artifact round trips.
Exercise cross-feature failures and check their diagnostics. Measure
time, memory, and scaling on complete graphs as well as focused inputs.
This is the final integration assignment. Use the earlier
[PA37 self-hosting milestone](../pa37/README.md) for the separate strict reproduction check.
