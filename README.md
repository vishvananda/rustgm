# RustGM

A cumulative Rust compiler course and its maintainer reference implementation.
The destination is Rust source to typed LowIR, including original upstream core,
alloc and std and real crate builds. CPPGM supplies the LowIR reader, validator
and native backend. Use its library for direct native object emission.

This is the **solution repository**, following cppgm-extended's arrangement:
`dev/` owns the implementation; `paN/` owns handouts, fixtures and committed
text oracles. The separate [student repository](https://github.com/vishvananda/rustgm-assignments)
contains the assignment materials, starter code and pinned reference tools.

RustGM code and original course materials are licensed under [Apache-2.0](LICENSE).
See [NOTICE](NOTICE) for third-party terms and attribution.

## Reference compiler

The implementation in `dev/` comes from the Sol `opt` branch at
`d8360009`, with frontend fixes through `00b4b4f4` on
`urustc-integration`. It also includes the scalar rotation, derived enum
comparison and constant pointer niche fixes from `5de67cbd`, `f4b21e58`
and `aa2b5e11`. The hosted compiler includes later Sol work on
function attributes, argument passing and reuse of checked metadata.
The command line, reference wrapper, object emitter
and self-hosted stages use this implementation. The course retains its
own dependency lock, proc-macro protocol and pinned CPPGM ABI 6 backend.

For a standalone Rust 2024 crate, `rustgm::analyze(source)` checks the
source in memory. The returned `Analysis` exposes lint codes and messages
through `warnings()`. Use `write_types` and `write_counts` to inspect the
same result. This entry point has no file, environment or macro host inputs.

For full driver requests, `rustgm::run` accepts arguments and an object
backend factory. Only an object request
opens CPPGM. The separate bridge package also owns the standalone LowIR
model used to construct the independent backend handshake.

Run `make test-compiler RUSTGM_TEST_APP=/path/to/rustgm` to check an existing
executable against the [public integration suites](TESTING_AND_REFERENCES.md#testing-another-compiler).
The migration is in progress. See the [test migration inventory](tests/porting/README.md)
and [compiler regressions](tests/reductions/README.md) for scope.

## Current state

- PA1 has a working safe Rust lexer, its draft handout and an executed oracle
  suite with original and pinned upstream fixtures.
- PA2 has typed literal decoding, target numeric conversion, a draft handout
  and text oracles independently checked against rustc values and rejections.
- PA3 has flat token trees, doc/attribute syntax, typed configuration facts,
  custom cfg options and independently checked text oracles.
- PA4 has a bounded expression/statement parser, dense typed syntax arenas,
  macro captures and independently checked text oracles.
- PA5 has crate/item/type/pattern syntax, attribute ownership and configuration
  traversal that excludes disabled nodes before literal/semantic work.
- PA6 has owned module loading, NFC name interning, lexical scopes, privacy,
  namespace-directed references and imports with independently checked text oracles.
- PA7 has ordered macro matching, cached fragment parsing, typed transcription
  and independently checked repetition/follow-set/ambiguity oracles.
- PA8 has worklist expansion, mixed-site hygiene, macro/name resolution, eager
  builtins, cached source inclusion and independently checked text oracles.
- PA9 has canonical types, signature elaboration, scalar inference/coercions,
  selected operation/control facts and independently checked type-view oracles.
- PA10 has typed function/initializer CFGs, explicit storage and evaluation order,
  text oracles and independent CFG execution checks against rustc.
- PA11 lowers checked scalar Rust procedures into typed LowIR, with committed
  text oracles and independent native execution through the pinned CPPGM backend.
- PA12 adds concrete owned aggregates, discriminants, checked indexing and
  aggregate calls, with layout vectors and independent native execution checks.
- PA13 adds selected patterns, coverage, owned decisions, conditional bindings,
  guard retries and constant patterns, with 796 text-oracle cases. Borrowed,
  text and dynamic-slice inspections retain explicit pending execution proofs.
- PA14 publishes move/initialization and Copy/Clone proofs through ownership
  views, with 124 course cases and independent native controls.
- PA15 proves lifetime contracts and exposes region identities, assumptions and
  requirements, with 202 independently checked text-oracle cases.
- PA16 checks loans, storage and non-lexical lifetimes and lowers checked
  references, with 308 cases including 122 native executions.
- PA17 proves destructor lifetimes and lowers ordered conditional cleanup, with
  205 course cases, 135 native programs and 33 independently observed drop-order
  traces.
- PA18 checks generic templates and emits demanded function, constructor and
  destructor instances, with 449 course cases, 277 native executions and three
  explicit code-generation-only controls.
- PA19 provides trait/method semantic inspection and checked static dispatch, with
  1,124 cases and 285 native execution controls.
- PA20 adds associated types/constants, normalized trait contracts and recursive
  selection, with 1,382 text-oracle cases and 508 native execution controls.
- PA21 adds higher-ranked bounds, GATs, opaque results and precise captures,
  with 744 text-oracle cases and 260 native execution controls.
- PA22 adds unsized storage tails, proved coercions and raw pointer metadata,
  with 356 text-oracle cases, 120 native executions and 134 compile-only controls.
- PA23 adds trait objects, vtables, upcasting and marker obligations, with
  400 text-oracle cases, 86 native executions and 177 compile-only controls.
- PA24 adds precise closure captures, call-trait adapters and callable objects,
  with 467 text-oracle cases, 311 native executions, two code-generation controls
  and ten entry-free library object controls.
- PA25–PA30 implement constant evaluation (including constant memory and
  callables), language and library hooks (including derives and formatting),
  unsafe language and raw validity, intrinsics and atomics, separate-crate
  metadata and generic/provided body transport, and foreign C interfaces.
- PA31–PA37 complete source-declared compiler bindings, standalone `core`,
  `alloc`, mixed-edition crate builds and build scripts, 12 unmodified upstream
  crate consumers (`itoa`, `serde_core`, `memchr`, `zmij`, `serde_json`,
  `unicode-ident`, `tinyvec`, `unicode-normalization`), `std`, and the
  reproducible PA37 self-hosting milestone.
- PA38–PA45 complete the follow-on and full self-hosting track: RustGM-built
  host build scripts and procedural macros (PA38–PA39), native stack unwinding
  (PA40), Rust 2015–2024 edition closure (PA41), target features, SIMD and
  inline assembly (PA42), async state machines and async ownership/drop
  (PA43–PA44), and final frontend acceptance plus complete F1–F4 self-hosting
  through PA45, including `dev/backend-bridge`.
- PA46 lets Cargo invoke RustGM to compile workspace dependencies, build
  scripts and tests. See the [Cargo builds plan](docs/cargo-builds-plan.md) and its
  [release record](docs/pa46-cargo-builds-release.md). All 46 assignments
  (43/43 work units) are implemented and released.

Read [ROADMAP.md](ROADMAP.md), [spec.md](spec.md),
[TESTING_AND_REFERENCES.md](TESTING_AND_REFERENCES.md) and
[the upstream test research](docs/upstream-tests.md).
The [library bootstrap plan](docs/library-bootstrap-roadmap.md) prioritizes
generic crate transport, source-declared compiler bindings and upstream libraries
before async. Ordinary library APIs come from upstream Rust sources.
The [Rust 1.98.0 Reference](doc/README.md) is vendored for offline reading.

## Build and validate

```sh
make
make test
make test-report
make test-reductions
make -C pa1 test
make lint
make setup-audit
make audit-rust
make test-harness test-upstream
```

Rust 1.98.0 is pinned by `rust-toolchain.toml`. The course language profile is
the same release, initially edition 2024, Linux x86-64. Frontend dependencies supply Unicode XID property tables and NFC normalization;
they do not implement Rust frontend phases.
See [dependency review](docs/dependencies.md).

Run `dev/rustgm --emit-tokens source.rs`, `dev/rustgm --emit-literals source.rs`,
`dev/rustgm --emit-token-trees source.rs`, or `dev/rustgm --emit-ast expression.rs`, or `dev/rustgm --emit-crate-ast crate.rs`, or `dev/rustgm --emit-names crate.rs`,
or `dev/rustgm --emit-types crate.rs`, `--emit-layouts`, `--emit-body-ir`, `--emit-ownership`,
`--emit-regions`, `--emit-loans`, `--emit-constants` or `--emit-lowir`,
or pass source on stdin. The reference
wrapper `dev/rustgm-ref` invokes the same maintained solution. Override
`RUSTGM_TEST_APP=/absolute/path/to/candidate` to test another implementation
against the committed oracles without regenerating them.

For PA19 through PA21, the semantic views are `--emit-semantics`,
`--emit-trait-semantics` and `--emit-generic-semantics`. The maintainer-only
`--count-*` measurements are tested separately by `make test-reductions`.

## LowIR backend

Prefer urustc's in-process LowIR library for native code generation. Build the
checked program through the library API and hand the resulting ELF object to
the host linker. Keep `--emit-lowir` as the course/debug view. The commands
below exercise the reference compiler's text compatibility path as well as the
library. Install the release pinned by `backend.lock.json` and
`backend.distribution.json`:

```sh
python3 scripts/setup_backend.py
make test-backend test-native
dev/rustgm --emit-object --object-opt-level=3 -o obj/program.o program.rs
dev/rustgm --emit-lowir -o obj/program.lowir program.rs
python3 scripts/backend.py obj/program.lowir -o obj/program
```

The lock records the release commit and the hash of each tool, of the LowIR
library and of its headers. The installer downloads the package, or takes an
already downloaded one with `--bundle PATH`, checks it and every locked file,
and keeps private read-only copies under `obj/backend/pins/`. The local
configuration contains machine paths and stays outside Git.

The [backend lock](backend.lock.json) pins [urustc v0.15.5](https://github.com/urustc/urustc/releases/tag/v0.15.5).
Its `liburc_c_api` provides ABI 6. The Cargo driver requests separate
function and data sections through `cppgm_lowir_compile_with_flags`.
Use `liburc_c_api.a` for static linking or `liburc_c_api.so` for dynamic
loading. The release also supplies `lowir`, `lowir2native` and `cppgm`.
A locally rebuilt package needs its own reviewed hashes and backend checks.

## Student export

[Preview and release the assignment repository](docs/student-export.md) from
a committed revision. The exported starter and LowIR library example use the
same verified backend pin as the maintainer tools.

## Growing an assignment

Develop the handout, maintainer implementation and tests together. Declare
expected success/rejection independently of generated output; generate text
references with `make ref-test-paN`, review the diff, cross-check against the
pinned Rust toolchain, and preserve every earlier active suite. Only then add
the assignment to the accepted report. Do not mistake a skeleton for a pass.

`make perf` retains raw time/RSS samples and verifies deterministic token
counts on scaled inputs. Performance changes require frozen A/B binaries and
the paired measurement procedure in `spec.md`; a single timing is not a gate.
`make perf-literals` measures the literal interpreter and suffixed float
conversion with the same procedure, including full rendered-output checks.

`make perf-ast` measures expression/statement parsing with frozen inputs, full
output equality and the same paired scaling procedure.

`make perf-crate-ast` measures complete crate syntax and configuration with the
same frozen-snapshot procedure.

`make perf-names` measures source ownership, modules, interning and resolution,
including glob propagation, with deterministic full-output checks.

`make perf-types` measures the expanded/resolved scalar frontend through type
checking with immutable binaries, full-output equality, A/A calibration and
paired scaling runs. See [PA9 validation](docs/pa9-validation.md).

`make perf-layouts` measures cached layout inspection at 1k/4k/16k nominal
declarations and array aliases, with frozen inputs and full-output checks.
See [PA12 validation](docs/pa12-validation.md).

`make perf-lowir` measures demanded scalar lowering with frozen sources, full
output equality, A/A calibration and paired blocks. See
[PA11 validation](docs/pa11-validation.md) for the executable profile and evidence.
