# RustGM Programming Assignment 46 — Frontend acceptance and self-hosting

Qualify the complete configured Rust 1.98.0 frontend for Linux x86-64.
Exercise combinations of language features through checked LowIR, native
execution, hosted `std` runs (`panic=abort` and `panic=unwind`), cross-crate
artifacts, and full self-hosting. All previously carried PA25–PA37 requirements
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

Use one frozen graph for both compiler generations. Your compiler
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
- Run every ordinary assignment check with stage 1. Include the standard
  library and upstream graphs, the build driver, the build scripts, macro
  hosts, hosted runtime checks, [Cargo builds](../pa45/README.md) and
  this assignment's own ordinary suite. Never start another self-hosting
  run inside this ladder.
- Stage 2 must match stage 1 byte for byte (`MATCH rustgm`), and the negative
  controls (a perturbed stage 2 executable and a nonzero bring-up record) must
  be rejected.

## Check your implementation

From the repository root (after `make setup-backend` and `make setup-rust-src`),
run the frontend-acceptance text suite and hosted `std` checks:

```sh
make -C pa46 test
```

This runs the 10 cross-feature fixtures in `pa46/tests/manifest.json` (covering
const memory/callables, derives/operators, unsafe unions/raw slices, C ABI
interop, generics/traits/GATs, closures/trait objects, macros/editions,
pinning/async/drop, and cross-feature diagnostics) and then runs
`make -C pa46 test-hosted` for both `panic=abort` (`pa46/tests/hosted-abort.json`)
and `panic=unwind` (`pa46/tests/hosted-unwind.json`) over the original `std`
sources.

For quick feedback, `make -C pa46 test-text` runs the ten text cases
independently. The ordinary grade above and the self-hosting gate below
are both required for PA46.

Before a full run, try the [PA38 token checks](../pa38/README.md#check-token-origins)
with the stage 1 executable. A checked arithmetic error in expansion can
abort the host before it returns a diagnostic. Compare the first failing
invocation under both compilers.

Run the complete PA46 self-hosting gate (`pa46/tests/suite.json` and
`pa46/configuration.json`) with:

```sh
make -C pa46 test-self-hosting
```

When a group fails, inspect its first failing case. A negative host-tool
case must reject with its declared diagnostic. An abort is a different
outcome. Check the failing invocation under both compilers.

## Reproducible builds

Use a release seed built with the pinned Rust 1.98.0 toolchain and the
locked dependencies. Freeze the original source tree, selected features,
recorded sysroot configuration, build settings and linker identities.
Stage 0 compiles stage 1, then stage 1 compiles the same sources into
stage 2. Require zero bring-up records, unproven obligations, waivers
and trapping stubs. Compare the native objects and linked executables
of stages 1 and 2. The seed is outside this comparison.

The default transport sends typed LowIR to the pinned library. Support
`--emit-object --object-opt-level=3` with `-o` and
`--native-links-output`. Run `make backend-example` for the library API.
For serialized LowIR use `make -C pa46 test-self-hosting PA46_ARTIFACT=lowir`.
The same native comparison applies. Both routes require CPPGM `-O3`.

## Repeat a full check

From the root, `make inception` runs the complete self-hosting gate.
For a full assignment grade including the ordinary checks use
`python3 scripts/verify_assignment.py pa46 --mode full` in the student
checkout. Inspect `accepted` in its report. A passing short bootstrap
cannot satisfy this grade.

For diagnosis try the following commands in sequence.

```sh
make -C pa46 stage1
make -C pa46 test-pa12
make -C pa46 test-through-pa24
make -C pa46 stage2
make -C pa46 compare
make -C pa46 negative-controls
```

The individual and cumulative ladder targets cover PA1 through PA30.
`make bootstrap` runs the short PA1–PA24 ladder between the two builds.
The full ladder includes these suites once. Both paths cache verified
generations under `obj/pa46` and keep distinct ladder evidence. A change
to compiler sources, dependencies, configuration, tools or artifacts
invalidates the affected work. Comparison and negative controls always
run. Use `PA46_ARGS=--force-rebuild` for a fresh build.

Student builds discover the packages in `Cargo.toml` and `Cargo.lock`.
For a custom graph put the guest list in `pa46/student-configuration.json`.
Keep source paths, features, editions and dependency identities stable.
When diagnosing a mismatch, save the failing command, compiler hashes
and first diagnostic. Replay the input under the seed and stage 1.
Comparing a saved LowIR module at levels 0 and 3 can separate a lowering
failure from native optimization. Recheck the fix at the required level.
