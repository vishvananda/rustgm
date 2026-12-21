# RustGM Programming Assignment 45 — Frontend acceptance

Qualify the complete configured Rust 1.98.0 frontend for Linux x86-64.
Exercise combinations of language features through checked LowIR, native
execution, hosted `std` runs (`panic=abort` and `panic=unwind`), cross-crate
artifacts, and full self-hosting. All previously carried PA25–PA35 requirements
are released in their owning assignments and exercised together here alongside
editions, macros, ownership, unwinding, async, and complete self-hosting.

## Cross-feature integration

| Earlier assignment | Features exercised together here |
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

- Build every stage with your compiler's declared Cargo profile and CPPGM
  `-O3`, with zero bring-up records. Plan the standard library's features and
  recorded build-script outputs as the pinned toolchain does.
- Build every Rust package of your compiler with stage 1, including any
  in-process backend bridge with its build script and C interface.
- Run every active assignment suite (PA1–PA45) through stage 1, including
  the PA32–PA36 library/upstream graphs, PA38–PA39 host tools and procedural
  macros, and PA40–PA45 hosted/runtime checks. A later active suite in your
  checkout joins the ladder too: PA46 runs its Cargo builds with stage 1 as
  rustc.
- Stage 2 must match stage 1 byte for byte (`MATCH rustgm`), and the negative
  controls (a perturbed stage 2 executable and a nonzero bring-up record) must
  be rejected.

## Check your implementation

From the repository root (after `make setup-backend` and `make setup-rust-src`),
run the frontend-acceptance text suite and hosted `std` checks:

```sh
make -C pa45 test
```

This runs the 10 cross-feature fixtures in `pa45/tests/manifest.json` (covering
const memory/callables, derives/operators, unsafe unions/raw slices, C ABI
interop, generics/traits/GATs, closures/trait objects, macros/editions,
pinning/async/drop, and cross-feature diagnostics) and then runs
`make -C pa45 test-hosted` for both `panic=abort` (`pa45/tests/hosted-abort.json`)
and `panic=unwind` (`pa45/tests/hosted-unwind.json`) over the original `std`
sources.

For quick feedback, `make -C pa45 test-text` runs the ten text cases
independently. The ordinary grade above and the self-hosting gate below
are both required for PA45.

Before a full run, try the [PA38 token checks](../pa38/README.md#check-token-origins)
with the stage 1 executable. A checked arithmetic error in expansion can
abort the host before it returns a diagnostic. Compare the first failing
invocation under both compilers.

Run the complete PA45 self-hosting gate (`pa45/tests/suite.json` and
`pa45/configuration.json`) with:

```sh
make -C pa45 test-self-hosting
```

When the ladder reports a failed group, locate its first failing case in
the saved evidence. In particular, a negative host-tool case must reject
with the expected diagnostic. An abort is a different outcome. Follow
[PA37’s replay procedure](../pa37/README.md#repeat-a-full-check) before
rerunning the complete gate.

Stage 1 runs the full assignment ladder, including the PA1–PA24 suites,
without starting another PA37 build. The driver verifies saved work as in
PA37, rebuilds stale generations and always repeats the byte comparison and
negative controls. Use `PA45_ARGS=--force-rebuild` for a fresh run.

```sh
make -C pa45 test-self-hosting PA45_ARTIFACT=lowir
```

This selects the text compatibility path. Both transports require `-O3`.
Use the earlier
[PA37 self-hosting milestone](../pa37/README.md) (`make inception` /
`make -C pa37 test`) for the shorter PA1–PA24 self-hosting milestone gate.
