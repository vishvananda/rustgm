# RustGM programming assignments

The assignment directories contain the handouts, fixture manifests and expected
output. Start with [PA1](pa1/README.md) and implement the compiler in `src/`.
Use Rust, Cargo, Python 3 and GNU Make. The pinned Rust toolchain is declared in
`rust-toolchain.toml`. The course target is Linux x86-64.

The starter code and original course materials are licensed under [Apache-2.0](LICENSE).
See [NOTICE](NOTICE) for third-party terms and attribution.

```sh
make
make -C pa1 test
```

Each assignment's `test` target builds your compiler and compares its output
and exit status with the expected results. The initial compiler reports an
unimplemented mode. See each handout for the grading command and inputs.
For text suites, `tests/manifest.json` gives the case list and options.
Each text fixture's `.ref`, `.ref.stderr`, and
`.ref.exit_status` files give reference output, diagnostics, and status.
Diagnostics and status are checked exactly. The LowIR execution rule below
determines how the grader checks successful program output.
Test reports are written to `obj/tests/`. Set
`RUSTGM_TEST_APP=/absolute/path/to/rustgm` to test an existing executable.

For a published assignment export on Linux x86-64, install and run the pinned
reference compiler with:

```sh
make setup-reference
make -C pa1 test RUSTGM_TEST_APP="$(pwd)/obj/reference/rustgm"
```

`reference.lock.json` ties the executable to the exported source revision and
LowIR backend lock. The installer verifies the archive and executable hashes.

## How executable LowIR cases are graded

Run `make setup-backend` before testing executable cases. For a successful
`--emit-lowir` case with `native.kind` set to `execute` (the default for
a native case), the grader validates and compiles your LowIR with the pinned
LowIR backend at `-O0`. It links your provider crates and any declared host
driver or C/C++ providers. Your program must produce the manifest's exact
`native.stdout` (empty by default), empty stderr and the declared normal or
panic termination. A backend failure, link failure or timeout fails the case.
The reference LowIR is available for debugging. Your internal names, frame
layout and control flow can differ when the observable behavior agrees.

PA11, PA12, PA17 and PA18 teach the printed LowIR representation, including
aggregate layout, destructor glue and specialization order. They retain exact
text comparison. Compile-only and object cases, rejections and inspection
views also retain their existing checks. The `text` gate runs both kinds of
checks. Each case in `results.json` records `comparison` as `text` or `native`.
The PA37 and PA45 comparisons between compiler generations remain byte-exact.

## Check progress or grade an assignment

Run the verification driver at the export root. It prints one JSON document
to stdout. It builds your compiler unless you supply `--app PATH`. PA37 and
the PA45 self-hosting gate always refresh the Cargo seed from this checkout.

```sh
python3 scripts/verify_assignment.py pa12 --case "$(jq -r '.cases[0].path' pa12/tests/manifest.json)"
python3 scripts/verify_assignment.py pa38 --family scripts
python3 scripts/verify_assignment.py pa42 --gate hosted
python3 scripts/verify_assignment.py pa45 --mode ordinary
python3 scripts/verify_assignment.py pa37 --mode full --artifact lowir
python3 scripts/verify_assignment.py pa45 --mode full --json-out obj/pa45-grade.json
```

- **Progress** is the default. It runs the first ordinary gate, or builds
  stage 1 for PA37. Choose a gate with `--gate`. PA37 also offers `stage1`,
  `ladder`, `stage2`, `compare` and `negative-controls` separately. Later
  phases use existing artifacts. Use `--case` for a manifest path, consumer
  name or host-tool expansion/program name. Host tools can run prerequisites.
- **Ordinary** runs all checks for the assignment except self-hosting. For
  PA45 this is `make -C pa45 test`. PA37 only has a self-hosting grade.
- **Full** runs every required gate for the named assignment. Only a
  successful full invocation sets `accepted` to true. Grade earlier
  assignments separately when checking a sequence. The self-hosting gates
  run their own stage 1 ladders. Ordinary and full modes disallow filters.

Read `export.json` under `verification.stages.paN` for gate names, Make
targets, units and expected counts. For example, PA38's 46 declared cases
produce 49 rows including the PA34 replay, host identity and scaling checks.
PA39 produces 18 rows. On text assignments, `make -C paN test-text` runs
the text suite alone. For filtered consumer or host-tool Make runs use
`test-selected` with `CONSUMER_ARGS`, `PA38_ARGS` or `PA39_ARGS`.

The driver exits zero when the selected checks passed. Read `required`,
`selected`, `deferred`, `passed` and `accepted` together. Each entry in
`gates` gives the command, process status, log directory and failures.
Case grades include their scope, count and path to the detailed JSON.
Hosted coverage lists executions, compile-only fixtures with missing CPU
features, and expected rejections. Check the gate status even if every
reported case passed. A setup, replay or reproducibility check can fail too.

Use `--work DIR` (alias `--evidence-root DIR`) to replace the default
`obj/verification` parent. Each assignment and mode retains the latest pass
and latest failure. Successful runs keep logs and grading JSON. Failed text
cases also keep their actual output, diagnostics and exit status. Copy a
report elsewhere with `--json-out FILE` or place a `.keep-artifacts` file
inside a run directory to keep it across retries. The PA37 and PA45 build
caches remain in `obj/pa37` and `obj/pa45` when you change scratch space.

## Isolate a discrepancy

Start with the manifest entry in the export you were assigned. Use the same
revision for the runner, reference executable and any audit of protected
paths. When updating the export, check the audit baseline before comparing
your edits. A fixture may have moved to another assignment.

Reproduce the mode, edition, flags, input method and companion files. Use the
runner for crate graphs. Compare the exit status, diagnostics and output
separately. The first changed definition or proof can explain hundreds of
later numbering differences.

If you believe a reference is wrong, reduce the example and keep a nearby
control that changes just one fact. Check language behavior with pinned
rustc and representation against the handout. Record the export revision,
commands, rule and both results. When authorized to correct a reference,
rerun the affected suite and keep that evidence with the change. The runner
also checks the manifest verdict. If that verdict is disputed and the
manifest is protected, report the discrepancy with the control. Editing
the status sidecar alone cannot resolve it.

## Check scaling early

Try doubling a repeated operation, then double unrelated declarations while
holding the operation fixed. Count work such as candidates visited, types
copied or proof steps. Increasing work per operation suggests a repeated scan
or reconstruction. If you share results, vary one relevant input, such as a
substitution or binder, to check that distinct requests stay distinct. Choose
the representation that fits your compiler. The observable results, ordering
rules and published limits are the contract.

Before a long run, check space on the filesystem holding `obj/`. Preserve the
command, compiler identity, last passing summary and first failure before
clearing obsolete scratch files. After a disk or tool failure, rerun that
step before interpreting the test count.

## Course order

1. Work through PA1–PA30 in order. PA29 establishes separate compilation,
   including the shared metadata for generic bodies used by fresh clients.
2. Complete PA31's source bindings and runtime integration (`make -C pa31 test`).
   Before running PA32–PA46, install the pinned Rust 1.98.0 library sources
   and locked PA35 crates once with `make setup-rust-src` (or set
   `RUSTGM_RUST_SRC` to an existing pinned checkout).
3. In PA32 (`make -C pa32 test`), build standalone `core` and run all 18
   independently compiled `no_std` consumers.
4. Build `alloc` in PA33 (`make -C pa33 test`), complete editions and crate
   builds in PA34 (`make -C pa34 test`), run all 12 upstream crate consumers
   (`itoa`, `serde_core`, `memchr`, `zmij`, `serde_json`, `unicode-ident`,
   `tinyvec`, `unicode-normalization`) in PA35 (`make -C pa35 test`), and build
   `std` in PA36 (`make -C pa36 test`).
5. Complete the **initial self-hosting milestone (PA37)** with `make inception`
   (or `make -C pa37 test`). Stage 1 runs the PA1–PA24 suites
   (`make -C pa37 test-through-pa24`) and stage 2 must reproduce stage 1 byte
   for byte (`MATCH rustgm`).
6. Complete the **follow-on and full self-hosting track (PA38–PA45)**:
   host build scripts and procedural macros (`pa38`, `pa39`), stack unwinding
   (`pa40`), edition closure (`pa41`), target features, SIMD and inline
   assembly (`pa42`), async state machines and async ownership/drop (`pa43`,
   `pa44`), and final frontend acceptance plus complete self-hosting over the
   entire PA1–PA45 course ladder (`make -C pa45 test` and
   `make -C pa45 test-self-hosting`). From PA38 on, your compiler builds the
   build scripts and procedural-macro crates as well as every target crate.
7. Use your compiler as Cargo's Rust compiler in [PA46](pa46/README.md).
   Run `make -C pa46 test` for command lines, diagnostics and offline
   workspaces, then `make -C pa46 test-regressions` for the smaller cases
   extracted from real builds.

Every exported assignment folder (PA1–PA46) has a `README.md`, a grading suite
manifest, and a runnable `make -C paN test` target.

## LowIR backend

**Use urustc's in-process LowIR library for native code generation.** Lower
into a typed program, build the module through the library API and send its
ELF object to the host linker. You do not need to write a temporary LowIR file
or launch a parser for each native build. Keep `--emit-lowir` for the
assignments that grade [the text view](shared/lowir.md) and for debugging.

```sh
make setup-backend
make backend-example
```

[Start with the C example](examples/lowir-library/return42.c). It creates a
module through the public interface, validates it in memory, compiles it and
writes an ELF object. The library takes LowIR, not Rust source. Your compiler
still owns Rust parsing, semantics and lowering. The example needs Linux
x86-64 and a C compiler. Link the pinned `liburc_c_api.a` with
`-pthread -ldl -lm`. The ABI 6 example uses `cppgm_lowir_compile_with_flags`
to place each function and global in its own section. Pass
`-Wl,--gc-sections` to the linker driver so a small client can discard
unused code and data from the libraries it links.

Use `python3 scripts/backend.py obj/program.lowir -o obj/program` to try a text
example or use the compatibility path. [PA37](pa37/README.md) accepts that
path, but grades matching native objects and executables, so a library-based
build does not need to emit LowIR text at all.

`scripts/setup_backend.py --bundle PATH` installs from a downloaded bundle.
Either installation path verifies the bundle and the individual tool, library
and header hashes. The lock records the urustc release and library ABI.
