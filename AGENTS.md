# Repository guide

RustGM owns both the full maintainer frontend and its assignments. Read
`spec.md`, `ROADMAP.md`, the owning handout and `TESTING_AND_REFERENCES.md`.
The [acceleration plan](docs/acceleration-plan.md) is the current execution
path; its adopted direction is summarized below.

- Compiler code belongs in `dev/src/`; CLI, environment and process boundaries
  belong in `dev/bin/` or `scripts/`. Use idiomatic Rust names and safe code.
  The one exception is the FFI of the optional in-process backend bridge,
  confined to `dev/backend-bridge/src/ffi.rs`; each unsafe block there states
  why it is sound in a `// SAFETY:` comment. The frontend never depends on it.
- Put fixtures in the earliest `paN/tests/` that owns every feature they use.
  Every input must appear in the assignment's manifest. Preserve upstream
  attribution, original bytes and `third_party/sources.json` checksums.
- Register each maintainer integration root in its owning `dev/tests/suites/`
  group. Use `scripts/maintainer_suites.py run SUITE` for exact focused selection;
  `make test-harness` rejects missing or duplicate registrations.
- Never hand-edit generated references or bless outputs just to hide a failure.
  Declare expected outcomes before generating text oracles. Reference updates
  are authorized when developing a new contract, but must be independently
  checked and reviewed with implementation and fixtures.
- Planned assignments must fail, not return empty-suite success. Exit 86,
  signals, timeouts and panics are infrastructure/implementation failures.
- Reuse typed phase results. Do not call rustc, CPPGM or another frontend to
  implement Rust lexing, parsing, semantics or Rust-to-LowIR lowering.
  Use CPPGM only as the native backend or test executor. Prefer passing the
  checked, typed LowIR directly to its in-process library and emitting a native
  object. Keep the backend call outside the frontend library. Serialized LowIR
  belongs to explicit course views, debugging, and the compatibility adapter.
- Read CPPGM's specification and implementation for performance guidance;
  `docs/cppgm-spec.md` and `shared/CPPGM-NOTICE` record the initial baseline.
  Do not modify the active C++ or v5rust checkouts while working here.
- The development feedback budget is five minutes for static gates and test
  execution. Fastcheck queues for a slot first, and compile steps always finish
  and keep their caches under a separate ceiling that only catches a hung
  compiler; neither is charged to the budget.
  Use `make fastcheck FAST_ARGS='SUITE --lib-case full::test::path'`: cached
  unoptimized builds without debug symbols, exact affected regressions, strict
  Clippy for selected targets (including the CLI for integration/text
  selections) and the metadata, formatting and architecture gates. The gates run
  beside the compile, before any test, and each is skipped only when the
  fingerprint of everything it reads matches a passed run. The private
  harness is linted and linked in one Cargo build with `clippy-driver` as the
  compiler. The integration binaries and the CLI are built by rustc while one
  strict `clippy-driver` check of the same targets runs beside the build in
  `obj/rust/public-lint`, so Clippy's whole-crate passes stay off the build's
  critical path. Do not add another `cargo clippy`, `cargo check`, `cargo test`
  or `cargo test --lib` pass over the same targets. Unknown/empty
  selections and timeouts fail. Do not run a
  release build, all-target compilation, full private inventory, broad native
  sweep or performance matrix for each edit/new binary. Settle related edits
  and choose controls before running.
- Batch related edits into coherent checkpoints. Focused passing evidence is
  sufficient to integrate/push development work; retain honest pending checks.
  Before publishing to `main`, the integrator runs `make integration-check`:
  the whole private unit binary, every harness suite group and the active
  course text suites against one dev-fast build, one summary line per part.
  Its public targets and CLI are built at opt-level 1; fastcheck keeps level 0.
  Full release regular/native tests, uncached audits, all-target strict Clippy,
  harness, course text and independent suites run in scheduled/manual CI.
  Run `make test-upstream` after fixture changes and `make test-backend` after
  changing the backend contract or bridge. Assignment releases additionally run
  all active independent suites, full debug tests and their owning handout's
  release checks. `make test-maintainer` combines full release regular/native
  execution; do not repeat its library tests in a separate full private pass.
- Keep generated builds, logs and measurements in `obj/`, out of commits.
  Inspect Git state from the repository root. Commit only relevant work.
- Measure hot-path changes using immutable binaries, frozen inputs, A/A
  calibration and paired ABBA runs; preserve observations and output equality.
  During development, select changed-path scaling inputs and an ordinary control.
  Run measurements at meaningful algorithm checkpoints and the broad matrix at
  assignment release or when a regression needs investigation. During ordinary
  edits prefer bounded-work/scaling invariants over repeated profiling builds.
  Once checks pass, rerun only those invalidated by further changes or failures.

Clippy all/pedantic warnings are errors except for `too_many_lines`.
`scripts/rust_audit.py` enforces the function and closure limits of 240 code
lines or 360 for dispatch. Avoid unwrap, expect, panic, todo,
unimplemented and process exit in production. Narrow lint expectations require
reasons; blanket allowances and mechanical file splitting are prohibited.
The syntax-aware audit additionally checks file/function size, nesting, unsafe
code (accepted only in that FFI file, each block justified), duplicated blocks,
phase dependencies, misplaced environment access and layout assertions outside
`cfg(test)`. A `size_of`/`align_of` assertion in `dev/src` is a performance
guard marked `#[cfg(test)]` beside its type, evaluated only when rustc builds
the private unit harness, because `repr(Rust)` layout is unspecified and
RustGM's differs.

## Direction adopted 2026-11-20

Where an older rule in this file or another document conflicts with the points
below, these points win. Tool descriptions elsewhere in this file describe the
tools as they behave today; they change together with the tools.

- Performance work removes repeated queries, copies and revalidation before it
  tunes instructions or the host build. Measure user instructions and work
  counters on frozen inputs with byte-identical output. Paired wall-time runs
  are for milestones. Compare with rustc under identical workload settings.
  A change below 1% of instructions on the core graph that removes no class of
  repeated work is not worth a checkpoint.
- Work budgets are coarse runaway guards. A cache hit need not replay the
  debits or the first budget failure of the search it replaces. New tests
  assert outputs and scaling bounds, never exact work counts. When a justified
  change moves an existing exact-count assertion, redeclare it as an upper
  bound at the old value.
- Sealed tables are trusted. Validate a table once when it is sealed or
  published, then read its fields. Revalidation on read belongs to a
  self-check mode.
- Ownership, initialization, region and loan proofs run once per generic
  template. Instances resolve dispatch and elaborate drops.
- New tests are fixtures run against a prebuilt compiler. Add a Rust harness
  test only when it needs in-process access. Harness suites and the private
  unit binary run at checkpoints and integration, not on every edit.
- Do not add strict metadata-transport fixes until the export census sizes
  that work. PA37 is a strict whole-graph build; see its handout.
- One qualification per batch by cause. Receipts stay under `obj/`: do not
  narrate them in documents and do not make record-only commits. The handoff
  and roadmap change at milestones.
- The controller admits two heavy jobs at a time so that RustGM does not
  dominate a shared host. Queue for a slot; do not raise the job count.

## Direction adopted 2026-12-03

The [full self-hosting plan](docs/full-self-hosting-plan.md) governs PA38–PA45.
Where it conflicts with an older rule, it wins.

- **CPPGM's rule.** RustGM compiles every Rust crate in a graded build:
  - target crates
  - the sysroot from original sources
  - build scripts
  - procedural-macro crates and their dependencies
- **Never reimplement the library.** Use original std, `proc_macro`, `test`
  and crates.io sources unmodified. RustGM supplies only what rustc supplies
  itself: the proc-macro bridge's server half, generated entry tables and
  harnesses, entry points and builtins.
- **Roles of the pinned tools.** The pinned rustc is only the stage-0 seed, a
  test oracle and the source of recorded hosted configuration (the sysroot's
  features and build-script outputs). Cargo only plans. The host links and
  supplies the C runtime (crt, libc, libgcc).
- **Host tools** are whole-graph sessions over the std graph, cached by
  identity, until the alloc and std export census sizes separate compilation.
- **Gaps in earlier assignments.** When this work exposes a missing feature
  or test in an earlier assignment:
  - implement it and place its fixtures in the earliest owning `paN/tests/`
  - rerun that assignment's suite
  - record the change in its unit or requirement row

  Never waive the gap or defer it past the graph that needs it, even when
  that assignment is released or closed at a finite contract.

## Generated storage

- Check free space before every build, validation batch or benchmark. Use the
  Makefile targets or `python3 scripts/storage.py run -- COMMAND` for direct
  Cargo/test/measurement commands; `make fastcheck` supplies its own guards.
  Use `--no-prune` before `--` for other build-only commands. The wrapper reserves
  40 GiB locally and disables incremental caches outside `dev-fast` and
  `observe`. Fastcheck keeps bounded incremental caches under `obj/rust/dev-fast`,
  `obj/rust/private-lint/dev-fast` and `obj/rust/public-lint/dev-fast`; shared
  output caps include all three.
  `make observe` builds the optimized incremental `obj/rust/observe/rustgm` for
  whole-crate observation runs; fastcheck retires its older sessions likewise,
  and its binaries are never release, qualification or measurement evidence.
  Before resource admission, fastcheck retires older
  completed incremental sessions while preserving each crate's newest warm
  session, in-progress directories and explicit pins. At that idle boundary it
  also removes loose `deps/*.rcgu.o` linker scratch left by interrupted builds;
  hardlinked incremental copies, metadata and pinned directories remain intact.
  A known abandoned working session is retired only when its existing Rust
  session lock is free; locked, unknown and explicitly pinned sessions remain.
  It refuses active work or
  symlinked cache paths and records retirement under `obj/cleanup/`.
  Retire the whole cache with `make tidy-build` when obsolete.
  GitHub Actions defaults to an 8 GiB reserve. Do not lower the local reserve to
  work around exhaustion: clean generated output first.
- Successful wrapped runs remove generated executables, object/metadata files
  and large rendering scratch files. Source inputs, diagnostics, receipts and
  raw timing observations remain. Failed runs retain artifacts for diagnosis;
  prune them after investigating. Never accumulate a fresh binary per historical
  test case or benchmark observation indefinitely.
- Cleanup losslessly compresses large rustc `*.long-type-N.txt` diagnostics to
  `.txt.gz`, verifies the restored bytes before removing the original, and records
  their SHA-256s. Other diagnostic text stays in place; use gzip to read an archive.
- When a script puts all disposable output in known directories, pass repeated
  `--prune-under obj/path` options before `--` to clean those directories without
  rescanning historical runs. Declare every output root; retain the default full
  scan for commands with scattered outputs. Scoped cleanup preserves pins,
  caches, symlink protections, the reserve and the exclusive lock.
- Use `make tidy` between work batches; `make tidy-build` also removes the
  rebuildable Cargo cache and the host-tool cache `obj/host-tools`, whose
  entries are keyed by compiler hash and accumulate with every rebuild.
  Cleanup refuses active compiler/test executables and
  shares an exclusive lock with wrapped commands. Do not run cleanup during
  measurements, and do not modify another checkout's outputs.
- Use `make tidy-archive` periodically to compact inactive PID-named scratch
  directories losslessly. It verifies restored file hashes before removing the
  originals, preserves pins/managed caches and writes a restore index under
  `obj/archives/`. Thousands of retained input directories make accounting scans
  slow even when generated binaries have already been pruned. With the shared
  controller, pass a justified cap via `ARCHIVE_RESOURCE_ARGS` as for other work.
- Put `.keep-artifacts` in the directory of the immutable baseline/candidate
  currently needed for comparison. Remove superseded pins after publishing a
  replacement. Keep only current baselines; historical receipts and hashes do
  not require retaining every old executable. Do not treat a pruned binary as
  available evidence for a new run: rebuild or restore it and verify its hash.
  After retiring a pin, explicitly prune its directory with
  `python3 scripts/storage.py prune --apply --prune-under obj/path`.
  Automatic post-run cleanup only considers files written during that run;
  removing a pin does not make an older executable eligible for that cleanup.

## Parallel implementation

When the local shared resource controller is configured, follow
[docs/parallel-work.md](docs/parallel-work.md). Every build, test, probe and
benchmark must use the storage/resource wrapper. Worktree isolation does not
provide a separate CPU, RAM or filesystem budget. Worker ownership, model
settings, queued assignments and integration requirements are in that document.
