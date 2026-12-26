# Assignment order after v3

The [student guide](../student/README.md#course-order) lists the current
sequence. Historical release reports keep their published numbers. Use the
student repository tag and its corresponding RustGM source tag together.

| Student tag | Source tag | Last assignment |
| --- | --- | --- |
| v1 | assignments-v1 | PA37, the original self-hosting milestone |
| v2 | assignments-v2 | PA45, complete frontend acceptance with native grading |
| v3 | assignments-v3 | PA46, Cargo builds |
| v4 | assignments-v4 | PA46, Cargo builds and ecosystem correctness |

## Moving a compiler forward

| v3 owner | Current owner | Contract |
| --- | --- | --- |
| PA1–PA34 | Same | Frontend, library foundations, mixed-edition builds and driver |
| PA36 | PA35 | Original std and platform |
| PA38 scripts | PA36 | Six build scripts, PA34 driver replay and the generated program |
| PA35 | PA37 | Twelve upstream consumers with RustGM-built scripts |
| PA38 macros | PA38 | Function-like macro hosts, expansions, native clients, identity and scaling |
| PA39–PA44 | Same | Derive through async ownership |
| PA46 | PA45 | Cargo and the installed regression runner |
| PA45 and PA37 | PA46 | Cross-feature checks and one complete self-hosting grade |

Start from a fresh student export, carrying over the compiler and its
dependencies. Preserve the new handouts, verification scripts, tests,
references and locks together. Keep original source bytes and crate names
even where a fixture contains an older assignment number. Use the new
paths when selecting cases. The recorded Cargo planner package name also
belongs to the original frozen graph.

Use `export.json` to select ordinary groups. PA36 owns script results.
PA38 builds its required scripts independently when needed. The shared
sysroot configuration is included with the first consumer suite. PA45
runs the workspace grade. The installed regression set remains separate.
PA46's ordinary checks run the cross-feature programs with the seed.
Only the final full grade runs the complete stage 1 ladder. It includes
the ordinary checks of PA46 itself and never starts another bootstrap.

## Self-hosting commands

Run `make bootstrap` to diagnose problems in the compiler's own sources
once the upstream graph works. This optional run tries PA1–PA24 and the
two native builds. Use `make inception` for the complete grade's
self-hosting portion. Both use `obj/pa46`, with separate summaries and
ladder receipts. The short run cannot substitute for full acceptance.
The maintainer export workflow checks all ordinary groups with the
packaged compiler and separately runs the short bootstrap twice to
check reproducibility and cache reuse.

A runner processing older pinned exports must use their own verification
metadata. Determine the final assignment and self-hosting owner from the
export. For current assignments the cumulative run through PA45 must
include Cargo and perform zero compiler bootstraps. PA46 adds exactly one
complete bootstrap. A short or filtered run is progress only.

## Earlier implementation and release decisions

The review below uses the stage numbers of its original releases.

The assignments follow their dependencies for implementation and release.
Assignment numbers identify feature ownership. Fixtures, feature tags,
historical receipts and student links keep their paths. The
machine-checked [work plan](../assignment-plan.json) supplies the actual order.
[The requirement ledger](assignment-requirements.json) retains all 46 audited
PA25–PA30 contract families, including every known missing/unsupported positive.
The owning handouts remain the full assignment contracts. No requirement is
deleted, converted to an expected Rust rejection or waived by this change.

The 2026-10-28 compilation-first refinement defers broader PA41 diagnostic parity
unless it blocks a real compilation path. Lint-level syntax and existing semantics
remain required. Explicit capped bring-up and final strict qualification have
separate evidence; the [execution plan](library-bootstrap-acceleration.md)
records that distinction without removing assignment obligations.

## Findings and adopted phase boundaries

The old cumulative chain introduced false dependencies. PA25's symbolic pointer
CTFE requires PA27/28 memory semantics, while runtime unsafe/atomic operations
do not require CTFE. Source operators/intrinsics need PA31 identities, but PA31
previously depended on the same operations through all prior assignments.
Core at PA32 needs PA34 editions/build support and PA42 SIMD/target/assembly.
Moving entire PAs earlier would preserve these cycles.

Split the responsibilities into explicit phase units instead:

- Local source identity, signatures and feature/header authority precede executing
  source intrinsic, callable, formatting and panic bodies. Whole PA31 stays open.
- Native unsafe places and runtime memory kernels precede symbolic constant
  storage. The typed scalar/closed-value const machine is independently useful.
- Declaration/signature metadata precedes generic bodies. Completed constant
  graphs depend on symbolic CTFE; local C calls do not depend on any metadata.
- Core's exact target/build/runtime prerequisites precede its artifact gate.
  Broader target/edition/unwind closure remains required, with its own exits.
- Original core-only crates start immediately after core; they need neither alloc
  nor std. Alloc and its consumers follow; std can proceed independently of
  completing every serde_json consumer.

Actual local Try includes the source-declaration prerequisite. Genuine
Formatter/panic consumers depend on source-hook dispatch, rather than canonical
bootstrap operators alone. Generic transport qualifies separate producer/fresh
consumer artifacts; it does not require the downstream whole-core artifact
as its own exit. These boundaries avoid recreating a cycle in prose while
keeping the JSON graph acyclic.

An edge names a required producer with the unit's documented profile. It does
not require unrelated full-language closure. The actual consumer still fails
on every active unsupported feature: a selected upstream source path cannot be
waived because its broader PA number is later. All required unused original
bodies/initializers still pay semantic checks; demand selects code generation
and fresh instance proof, not which invalid source is ignored.

The 2026-11-04 unchanged-core probe makes that boundary concrete: after genuine
FnPtr evidence/address lowering it reaches actual AsyncDrop in
`core/src/future/async_drop.rs`. PA31 source identity and PA43 async-signature/
future formation are prerequisites for this source even in the abort profile;
PA44/26 retain actual Pin/destructor consumers and PA29 their transport. Broader
async release need not precede all core work, but neither its later PA number
nor an empty placeholder body permits skipping an active source contract.
LIB-154 records this dependency; the unit graph is not being marked complete.

## Assignment status decisions

PA21–PA24 are now **implemented**, with explicit release-evidence links in
assignments.json. This recognizes their already completed course releases:

| PA | Existing release evidence |
| --- | --- |
| 14 | [Ownership validation](pa14-validation.md), reconciled 2026-11-15 |
| 21 | [Generic relationship qualification](pa21-validation.md) |
| 22 | [Unsized release](pa22-release.md) |
| 23 | [Trait-object release](pa23-release.md) |
| 24 | [Closure release and publication](pa24-release-review.md), [performance](pa24-final-performance.md) |

These statuses describe the documented pinned course profiles, not arbitrary
Rust compatibility or a new full qualification of the current compiler. PA14
joined them on 2026-11-15. The other PA1–PA20 stages remain implemented-draft;
[the reconciliation below](#pa1pa20-record-reconciliation) lists what each lacks.
The ordinary PA6/PA19 module-versus-primitive lookup regression has an actual
independently observed reducer and a separate repair lane; it is not excused as
SourceCore-only behavior. Internal/SourceCore shared numeric solver evidence
still needs an ordinary reproducer before changing its published PA21 profile
conclusion. Preserve PA13 and PA19's documented Reference/rustc differences.

### PA1–PA20 record reconciliation

Reviewed 2026-11-15 against the current manifests. A stage's existing evidence
supports `implemented` when a per-stage release record exists, the record
documents a release of the handout's profile with independent qualification,
the record and handout describe the suite that is published now, and neither
names an open pre-release item. With the release CLI built from `80229d28d`,
all 6,934 committed PA1–PA20 text cases pass, so no stage is blocked by a
failing oracle. With the same CLI, the independent rustc checks of PA2–PA20 and
the native checks of PA11–PA14 and PA16–PA20 were re-run the same day and all
pass. Every record except PA1's now carries that dated qualification entry, so
the last column lists what remains after it. PA14 is implemented. PA7 and PA11
now meet every condition; their status is unchanged until that change is
reviewed. "Test handout" is the stage's `tests/README.md`.

| PA | Record | Record total | Manifest | What remains |
| --- | --- | ---: | ---: | --- |
| 1 | none; [buildout handoff](buildout.md) only | 51 | 51 | A release record. The handout calls the lexer the first buildout slice and names three open items: the grammar-edge matrix, the deferred-invalid-token boundary with PA2/PA3 and an independent reference audit. No independent check of token streams exists to re-run, so PA1 has no qualification entry |
| 2 | none; buildout handoff only | 139 | 142 | A release record; the qualification is in the buildout handoff. The handout carries an unqualified wide floating extension |
| 3 | none; buildout handoff only | 88 | 93 | A release record; the qualification is in the buildout handoff |
| 4 | none; buildout handoff only | 181 | 200 | A release record; the qualification is in the buildout handoff |
| 5 | none; buildout handoff only | 213 | 231 | A release record; the qualification is in the buildout handoff. The handout defers attribute placement beyond its cases to PA41 |
| 6 | [pa6-validation](pa6-validation.md) | 153 | 259 | The module-versus-primitive lookup regression named above has no closing record |
| 7 | [pa7-validation](pa7-validation.md) | 181 | 183 | Nothing: qualified, status change pending review |
| 8 | [pa8-validation](pa8-validation.md) | 87 | 126 | The test handout still says 87 |
| 9 | [pa9-validation](pa9-validation.md) | 198, later 200 | 203 | The record calls PA9 an implemented draft |
| 10 | [pa10-validation](pa10-validation.md) | 47 | 81 | The handout still says 47 |
| 11 | [pa11-validation](pa11-validation.md) | 194 | 191 | Nothing: accounted for and qualified, status change pending review |
| 12 | [pa12-validation](pa12-validation.md) | 110, later 109 | 125 | The test handout still says 108 |
| 13 | [pa13-validation](pa13-validation.md) | 803 | 805 | The record says implemented-draft; the handout says 802 and the test handout 803 |
| 14 | [pa14-validation](pa14-validation.md) | 124 | 124 | Nothing: reconciled and implemented |
| 15 | [pa15-pa16-validation](pa15-pa16-validation.md) | 191 | 202 | The test handout still says 191 |
| 16 | [pa15-pa16-validation](pa15-pa16-validation.md) | 292 | 340 | The handout and test handout say 329 |
| 17 | [pa17-validation](pa17-validation.md) | 207 | 205 | The test handout still says 206 |
| 18 | [pa18-validation](pa18-validation.md) | 441 | 510 | The handout and test handout say 502 |
| 19 | [pa19-validation](pa19-validation.md) | 1,070 | 1,236 | The lookup regression has no closing record, and the handout keeps three redundant-binder differences as part of its draft contract |
| 20 | [pa20-validation](pa20-validation.md) | 1,343 | 1,627 | The handout lists its own conditions for a status change |

A qualification entry is one dated section in the stage's record that states
the current totals and the independent rustc and native results for them, as
the PA14 record does. The entries name the CLI they were run with; they do not
qualify later compiler commits.

**PA25–PA31, PA34, and PA35 finite contracts have zero remaining deferred work.**
All 9 units formerly carried by PA45 (`const-memory`, `const-callables`,
`format-derive`, `provided-profile`, `value-metadata`, `generic-transport`,
`host-graph-closure`, `core-crates`, and `alloc-crates`) and both PA45 units
(`complete-self-hosting` and `frontend-acceptance`) are implemented and
released (42/42 ordered units, 46/46 audited requirement families
`implemented_component`). Each finite-contract assignment's manifest is
composed from all of its released units, and PA45 is **implemented** with
complete release evidence in
[pa45-complete-self-hosting-release.md](pa45-complete-self-hosting-release.md)
and [pa45-frontend-acceptance-release.md](pa45-frontend-acceptance-release.md).

`implementation=implemented` on a work unit means its named finite profile has
implementation evidence. `publication=unpublished` means its release work is
still pending. Whole-PA implemented status requires its complete contract, all
owned unit releases, a nonempty active oracle manifest and release evidence.
An assignment that declares a finite contract is instead complete when at least
one of its units is released, its manifest is the union of its released unit
manifests, and every unreleased unit and uncovered requirement row is deferred
to a carrier that still owes its whole handout.
The harness rejects missing/future/cyclic dependencies, orphan requirements,
partial requirements mapped only to completed units, empty component publication,
whole-PA completion over unpublished work, a finite contract with no released
unit, and a closure whose deferred unit or row is dropped or not carried.

The publication inventory independently exposed missing unsafe-policy warnings:
The [qualified repair](unsafe-policy-warning-gap.md) now emits both required
warnings through the existing bounded sink, closing LIB-047. Component
publication remains pending. Its real canonical ManuallyDrop fixture requires operator-kernel;
that existing acyclic prerequisite now precedes it. No fixture or obligation is
removed to preserve an earlier implementation label.

The [operator counterexamples](operator-kernel-blockers.md) are now closed by
qualified selected-index capture and implicit assignment-demand joins. Their
original Rust-positive fixtures are accepted and execute unchanged. Broader
hook/derive obligations remain in their declared units; component publication
and the proposed complete fixture census still require release qualification.

## Adopted work order

The table follows the dependency order in [the assignment plan](../assignment-plan.json).
Each entry in the plan identifies prerequisites, scope and release evidence.
See [the shared resource policy](parallel-work.md) for concurrent work.

| Order | Owner | Work unit | Implementation | Publication |
| --- | --- | --- | --- | --- |
| 1 | PA29 | Crate identities and declaration metadata (`declarations`) | implemented | released |
| 2 | PA26 | Canonical operator and indexing kernels (`operator-kernel`) | implemented | released |
| 3 | PA27 | Unsafe permission and native places (`unsafe-places`) | implemented | released |
| 4 | PA30 | Local C ABI and linkage (`c-abi`) | implemented | released |
| 5 | PA31 | Local compiler declarations and attribute authority (`source-declarations`) | implemented | released |
| 6 | PA25 | Typed constant machine and inspection (`const-machine`) | implemented | released |
| 7 | PA28 | Runtime memory and scalar volatile kernels (`runtime-memory`) | implemented | released |
| 8 | PA28 | Core AtomicU32 protocol (`atomic-u32`) | implemented | released |
| 9 | PA26 | Core iteration and residual protocols (`iteration-kernel`) | implemented | released |
| 10 | PA27 | Interior mutation and wide-value validity (`raw-validity`) | implemented | released |
| 11 | PA25 | Symbolic constant storage and provenance (`const-memory`) | implemented | released |
| 12 | PA25 | Advanced const queries and callables (`const-callables`) | implemented | released |
| 13 | PA26 | Source operators, iteration and library hook closure (`hook-closure`) | implemented | released |
| 14 | PA26 | Built-in derives, formatting and panic consumers (`format-derive`) | implemented | released |
| 15 | PA28 | Source intrinsic and atomic family closure (`intrinsic-closure`) | implemented | released |
| 16 | PA42 | Nominal SIMD copy layout and C128 ABI (`simd-abi`) | implemented | released |
| 17 | PA42 | Typed target features and call permissions (`target-features`) | implemented | released |
| 18 | PA42 | Required core assembly path (`assembly`) | implemented | released |
| 19 | PA30 | Foreign representation and callable closure (`ffi-closure`) | implemented | released |
| 20 | PA29 | Completed constant and foreign value metadata (`value-metadata`) | implemented | released |
| 21 | PA29 | Provided-body public artifact profile (`provided-profile`) | implemented | released |
| 22 | PA29 | Generic and source body transport closure (`generic-transport`) | implemented | released |
| 23 | PA34 | Edition and crate build pipeline (`build-editions`) | implemented | released |
| 24 | PA34 | Remaining host graph and workspace closure (`host-graph-closure`) | implemented | released |
| 25 | PA31 | Compiler runtime and source callable integration (`source-runtime`) | implemented | released |
| 26 | PA32 | Original core artifact and independent consumers (`core-artifact`) | implemented | released |
| 27 | PA35 | Original core-only crate graph (`core-crates`) | implemented | released |
| 28 | PA33 | Original alloc and allocator/runtime consumers (`alloc-artifact`) | implemented | released |
| 29 | PA35 | Original alloc-only serde_json graph (`alloc-crates`) | implemented | released |
| 30 | PA36 | Original std and platform consumers (`std-artifact`) | implemented | released |
| 31 | PA35 | Original locked Unicode and tinyvec crate consumers (`unicode-crates`) | implemented | released |
| 32 | PA37 | Reproducible self-hosting (`self-hosting`) | implemented | released |
| 33 | PA38 | Build scripts compiled by RustGM (`host-tools`) | implemented | released |
| 34 | PA38 | Procedural macro host (`proc-host`) | implemented | released |
| 35 | PA39 | Original derives and attribute macros (`proc-derive`) | implemented | released |
| 36 | PA45 | Full self-hosting (`complete-self-hosting`) | implemented | released |
| 37 | PA40 | Unwinding and C-unwind (`unwind`) | implemented | released |
| 38 | PA41 | Remaining edition and attribute closure (`edition-closure`) | implemented | released |
| 39 | PA42 | Remaining target and assembly closure (`target-closure`) | implemented | released |
| 40 | PA43 | Async lowering (`async`) | implemented | released |
| 41 | PA44 | Async ownership and pinning (`async-ownership`) | implemented | released |
| 42 | PA45 | Complete frontend acceptance (`frontend-acceptance`) | implemented | released |
| 43 | PA46 | Cargo builds (`cargo-builds`) | implemented | released |

A fixture can declare `work_units` selecting its actual owning unit(s). Feature
owners are then checked against those units' transitive prerequisite graph and
the active PA1–PA24 foundation. Thus a source-hook fixture can explicitly depend
on PA31 declaration binding without an unrelated PA43 async exemption. Undeclared
legacy cases retain the existing numeric placement rule. This changes scheduling
and fixture validation, never semantic feature or execution permission.

## Next concrete work and publication queue

The [core census and transport plan](core-census-plan.md) supersedes the
numbered execution items below as of 2026-11-07. They remain historical context.

1. Integrator: close source-declarations' LIB-046 storage growth, then rerun
   unchanged original core once on the qualified compiler. Actual immutable
   debugger attribution shows cumulative storage67109064 bytes and combined
   work2940826 below the unchanged10M work cap. Published witness storage has
   169844 records and257732 capacity; per-witness small vectors dominate.
   Compact the same owner into exact witnesses plus one flat tree buffer; retain
   every attribute/input witness, prepay allocations and reject shifted ranges.
   Do not raise quotas or drop semantic/diagnostic policy.
2. B: ordinary PA6/19 fallback and the genuine str/slice chain are integrated.
   Continue actual
   Formatter/Arguments→panic/Abort. Freeze each ordinary/source outcome before
   observing it. This is hook/format closure, not another synthetic API factory.
3. C's typed target-feature handoff is integrated. Join it with the shared
   SIMD query in the real assembly consumer,
   then qualify backend capabilities and original `_mm_stream_ps` semantics.
   No AVX/runtime/export permission follows from the attribute alone.
4. Publish **operator-kernel** before its real ManuallyDrop-dependent
   **unsafe-places** consumer, then **c-abi**. The unsafe-policy warning repair
   (LIB-047) is qualified; its release inventory remains pending. For each:
   reconcile existing source/native/scaling evidence, inventory every fixture
   and unsupported residual, declare a nonempty component manifest, generate
   reviewed text oracles only after independent outcomes, and run missing release
   checks in CI. Next publish declaration metadata and the const machine.
   Parent PA27/30/29/25 statuses remain planned until their full remaining units
   close. Do not repeatedly rebuild a broad local release suite to rename a label.
5. After each coherent integration, check for a reusable original library artifact
   and fresh consumers. Advance complete source/body/policy transport against
   that exit, retaining all written bounds, const/stability/unsafe/caller policy
   and original/fresh-instance proof. Successful reduced submodules or parsing
   371 opened files are not a core build. All722 pinned inputs remain unchanged;
   no core/alloc/std artifact exists at adoption.

Current development checks are focused unoptimized builds with strict Clippy
all/pedantic, complete formatting and architecture/placement audits. Reuse
properly bound unchanged evidence. Scheduled/manual CI runs full release, native,
debug and independent suites. Component and whole-assignment releases additionally
run their actual handout release checks and appropriate performance qualification.
No source delegation or generated library replacement is permitted.

## Reorganization validation

The final metadata-only checkpoint passes234 harness tests, all active oracle
layout/provenance/discovery checks, maintainer registrations and original upstream
checksums in13.55s. The37-unit graph and46-family mapping also pass their
validator. Evidence is under `obj/parallel/assignment-reanalysis-v3/`; receipt
SHA-256 is `c4af28ffabd162d72faaa28c6ed78effc3b503bb2f535c649578c2f414f41d4a`.
The first graph check correctly caught requirement26.1 mapped only to a completed
kernel; its ordinary lookup residual now also maps to hook-closure. No compiler
behavior or reference bytes changed to obtain these status/plan results. This
is not a new full compiler release/performance run.

The fixture-dependency follow-up passes236 harness tests plus the same complete
layout/registration/upstream checks in13.30s (actual command time is retained
in `obj/parallel/assignment-reanalysis-v4/receipt.json`). It verifies an explicitly
owned source-binding prerequisite is admitted and unrelated future features
still reject. Legacy fixture and oracle bytes remain unchanged.

The source-wrapper checkpoint makes PA29's general source nominal declaration
transport an immediate artifact priority within `generic-transport`. Actual
struct/enum/union fields, variants, generics, constructors and policies need genuine
publication and fresh consumers. Existing source-function profiles do not close
that exit. Local ManuallyDrop/MaybeDangling behavior is qualified; its imported
requirement stays open. Source MaybeUninit (LIB-123) now has qualified local
constant and native behavior through actual hooks, union layout, validity and
CTFE. Its [native checkpoint](pa31-maybe-uninit-native-checkpoint.md) retains
the imported requirement and advances no whole assignment. The original-source
frontier is LIB-124, genuine TransmuteFrom/structured Assume and its validity,
layout and lifetime relation.
Root proceeds through these concrete units without activating a whole assignment
or changing the remaining contract ledger.
