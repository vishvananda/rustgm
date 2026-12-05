# RustGM handoff · 2026-12-05

## Where things stand

`main` is pushed to `origin`. Its commit `2c618082f` completes PA39, and this
handoff follows it. The previous handoff, with the November lane history, is
`git show 899260d90:handoff.md`.

- **PA1–PA39 are implemented.** PA1–PA13 and PA15–PA20 are recorded as
  `implemented-draft`; every other assignment through PA39 is `implemented`.
  PA25–PA30 were closed at finite contracts, and PA45 carries what they
  deferred.
- **Self-hosting (PA37).** RustGM builds itself from original core, alloc, std
  and its registry dependencies as one strict whole-graph session per stage.
  Stage 1 passes PA1–PA24, and stage 2 is byte-identical to stage 1.
- **Host tools (PA38).** RustGM compiles and runs build scripts, and it builds
  procedural-macro hosts over the original `proc_macro`. Each host is one
  whole-graph session over the std graph, cached by identity.
- **Derive and attribute macros (PA39).** RustGM compiles the original
  serde_derive graph: syn, quote, proc-macro2 and unicode-ident. It applies
  derive and attribute macros, and native serde round trips match rustc. The
  release record is [docs/pa39-derive-macros-release.md](docs/pa39-derive-macros-release.md).
  After the release, PA20 fixed the two inference gaps that record carried:
  an integer element still open under `Copied`/`Flatten` adapters is now
  inferred through `Copied`'s premise
  (`pa20/tests/spec/projections/member-inference/`).
- **PA40–PA45 are planned.** The [full self-hosting plan](docs/full-self-hosting-plan.md)
  governs them, and `AGENTS.md` states its rules.
- **Backend.** CPPGM v0.13.1 is pinned in `backend.lock.json` (2026-12-05).
  It fixes v0.12.0's `-O1` miscompile of an `f32` constant reloaded as an
  integer (`~/floatbug.md`), which had made a stage-1 compiler emit 0.0 for
  its `powi::<f32>` shim's 1.0. The pin moves only when the user asks.

## Remaining work through PA45

The plan's order applies: the F-gates first, then PA40–PA44 as demanded,
then PA45. Each line says where the work stands and the next step.

### PA45's self-hosting gate (unit `complete-self-hosting`, missing)

| Gate | State | Next |
| --- | --- | --- |
| F1 real configuration | Done for the PA32–PA36 consumers, PA37 and the PA38/PA39 host graphs (3d4fee78c). The seed and both stages use the declared `panic = "abort"` profile | `scripts/host_graph.py` still records the sysroot's own build-script outputs with the pinned toolchain. That is allowed as recorded configuration, but confirm that no hand-written sysroot cfg remains (`pa37/configuration.json`) |
| F2 host tools | PA38 and PA39 compile every build script and macro crate in their own suites with RustGM | PA34's host-graph executor is still qualified with the pinned toolchain (`docs/pa38-host-tools-release.md`, Carried). Run every Cargo-planned graph's tools through RustGM so that no rustc compiles anything after stage 0 |
| F3 every RustGM package | Not started | Stage 1 builds `dev/backend-bridge`: its build script, the C FFI and the pinned CPPGM library through `cc`. The self-built in-process compiler must pass PA1–PA24. `make test-backend` passes on v0.13.1, the bridge included |
| F4 complete toolchain | PA37's ladder stops at PA24. On v0.13.1 the stage-1 compiler also passes PA36's 14 consumers, `float-math` included | Run every active suite through the PA37 stage 1: text, consumers, build-driver, host tools, native and self-hosting. Stage 1 must also build the PA35 and PA39 graphs. The default `make inception` ladder then becomes every active suite |

### Separate compilation (decision 4)

The export census has sized only core. Extend it to alloc and std
(`dev/bin/crates.rs` refuses them today). One run sizes the strict transport
they need; decide on separate compilation from those numbers. Until then each
host tool and stage stays one whole-graph session. Consumer instance names
(`{providerSymbol}.i{index}`, `dev/src/lower/linkage.rs`) can collide with a
provider's own instances, and no test checks that.

### PA40 Panic and unwinding (unit `unwind`, partial)

PA40 selects the panic strategy for configuration and checking, including
scoped `ffi_unwind_calls`. Native foreign calls use the checked cleanup
edges for normal return, exceptions, and non-unwinding boundaries. A call
that unwinds leaves its result uninitialized. A second exception during
cleanup terminates. CPPGM v0.13.1's host ELF object driver supports these
landings in both the text and in-process paths. It binds its host tables to
`__gxx_personality_v0` even when LowIR declares another personality. A
host linker adapter retargets the personality symbol and its DWARF reference
in the Rust object. A native probe verified cleanup and payload preservation
with the original Rust personality supplied by its oracle. The intrinsic now
passes the caught exception pointer to the checked source callback. Whole-graph
export selection distinguishes the original abort and unwind panic runtimes.
An observation build compiled and linked the original `panic_unwind` sources.
It caught a typed Rust panic payload and matched rustc on arithmetic and bounds
cleanup order and on double-panic termination. Const execution keeps its own
cleanup paths, including when the same source function has native unwind edges.

Remaining work includes qualifying the hosted unwind configuration and adding
cleanup for panics from normal destruction. Switch the macro hosts to
unwinding for exact panic messages (PA38 carried item).

### PA41 Editions and attributes (unit `edition-closure`, missing)

This covers the edition-dependent rules for all four editions, and attribute
placement, form and permission checks. Only what the F-graphs demand is on
the self-hosting path; the rest is closure work. PA39 already fixed
`#[deprecated = "note"]` here.

### PA42 Target features and assembly

- `simd-abi` is implemented, but unpublished.
- `target-features` and `assembly` are partial. The plan records a qualified
  isolated handoff for `target-features` that awaits integration; find it
  before redoing the work.
- `target-closure` is partial.

The core prerequisite is `_mm_stream_ps`'s assembly path end to end.

### PA43 Async lowering and PA44 Async ownership (missing)

These cover coroutine state machines, suspension liveness, pinning,
cancellation and `AsyncDrop`. Nothing on the self-hosting path needs them.

### PA45 Frontend acceptance (unit `frontend-acceptance`, missing)

Beyond the F-gates, PA45 owes:

- **Units carried from PA25–PA30** (`pa45/MAINTAINER.md#carried-requirements`):
  `const-memory`, `const-callables`, `source-runtime`, `hook-closure`,
  `format-derive`, `generic-transport`, `raw-validity`, `intrinsic-closure`,
  `value-metadata`, `provided-profile` and `ffi-closure`. Their requirement rows
  are 25.3–25.9, 26.1, 26.3, 26.6–26.10, 27.4–27.7, 28.1, 28.4–28.6,
  29.2–29.6, 30.5 and 30.6.
- **Other open units:**
  - PA34 `host-graph-closure` (partial): Cargo workspace and feature-resolver
    edge cases beyond the finite contract.
  - PA35 `core-crates` (missing): original itoa and no-default-features
    serde_core.
  - PA35 `alloc-crates` (missing): serde_json over alloc.
- **The final requirements:** the complete feature census, debug locations,
  deterministic outputs and scaling.
- **The course derive gap:** a course crate derives only `Copy`, `Clone`,
  `PartialEq` and `Eq`. Other derives need the original library `derive`
  over the std graph (PA39 carried item).

## Speed

- **Test time.** The user asked for a CPPGM-like suite of a few minutes. The
  first pass on 2026-12-04 did three things:
  - removed the core-dump pipe (1.2 s per abort);
  - recorded rustc verdicts for the independent suites (1245 s → 127 s);
  - sized whole-graph jobs by memory (consumers 632 s → 246 s).

  What is left is mostly compiler and build time:
  - a touch rebuild of the 620K-line crate takes 30 s;
  - the private Clippy harness takes 66–270 s per edit;
  - a std-graph session takes 22–30 s, and its profile is flat;
  - PA37 takes 35–38 minutes;
  - the harness spawns rustc about 13K times a pass.

  Measure before proposing.
- **Compiler time.** The [acceleration plan](docs/acceleration-plan.md) lists
  the levers. Its state table predates PA37. Two levers matter most for
  whole-graph builds:
  - C1: type and prove only the demanded bodies of dependency crates.
  - C2: prove borrows and regions once per template.

  The November handoff found instances proved again per instance; check
  `dev/src/lower/instances/proof.rs` before starting C2.

## Procedures

- **One wrapped job at a time.** Every build, test or probe runs through
  `python3 scripts/storage.py run [--no-prune] [--max-output-gib N] -- …` or a
  Makefile target. `make fastcheck` and `make observe` wrap themselves.
  `--max-output-gib` is capped at 50. About 128 GiB is free.
- **Edits.** Run `make fastcheck FAST_ARGS='--max-output-gib 32 SUITE …
  --lib-case path --pa paN'`. `--pa` runs that assignment's course text
  with the dev-fast CLI.
- **Before `main` moves.** `make integration-check
  INTEGRATION_ARGS='--max-output-gib 36'` must pass every part (50) on the
  final tree, then `git merge --ff-only` from `/home/vishvananda/rustgm`.
- **Release qualification**, against `obj/rust/release/rustgm` built by
  `make all`:
  - `scripts/grade_host_tools.py [--stage pa39] --app REL --jobs 2`
  - `scripts/grade_consumers.py pa32|pa33|pa35|pa36 --app REL`
  - `scripts/check_native.py`, `check_syntax.py`, `check_literals.py`,
    `check_layouts.py pa12` and `check_rustc.py`
  - `scripts/upstream.py --verify`
  - `make -C pa37 test RUSTGM_STAGE0=REL` (about 35–38 minutes)

  `obj/p39-msg/qualify.sh` and `release-qualify.sh` run that sequence with
  one summary line per check.
- **Standing rules beyond `AGENTS.md`:**
  - Commits carry no trailers.
  - `rm` takes only literal, inspected paths.
  - The backend pin moves only on request.
  - Never hand-edit or bless references; rustc confirms a declared outcome
    first.
  - A gap found in an earlier assignment is fixed in its owner, never waived.

## Other worktrees

None of these was touched in the PA38–PA39 work. Three branches hold commits
that are not on `main`. Whether later work superseded them is unchecked:
inspect them before reusing or deleting anything, and ask before deleting.

| Worktree | Branch | Not on `main` |
| --- | --- | --- |
| `/mnt/vizier/rustgm-scratch/rustgm-backend-work` | `lane/selfhost-declaration-checkpoint-20261122` | 2 commits (str comparison trait calls, contextual callable receivers) plus 11 uncommitted lowering files |
| `/mnt/vizier/rustgm-scratch/rustgm-pa26-work` | `lane/selfhost-index-runtime-20261122` | 2 commits (pointer offsets and distances in strict builds) plus 11 uncommitted lowering files |
| `/mnt/vizier/rustgm-scratch/rustgm-core-alias-work` | `lane/core-iterator-reductions-20261124` | 22 commits, the last on 2026-11-25 |

The remaining worktrees (`rustgm-async-work`, `rustgm-pa29-work` and
`/mnt/vizier/rustgm-pa13-errata.2rwkNX/reference`) are clean and contained in
`main`.
