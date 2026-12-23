# RustGM Programming Assignment 46 — Frontend acceptance

The [student handout](README.md) gives the course instructions.

Status: **implemented**. All 43 ordered dependency units in
[`assignment-plan.json`](../assignment-plan.json) and all 46 audited
PA25–PA30 requirement families in
[`docs/assignment-requirements.json`](../docs/assignment-requirements.json)
are implemented and released. Release records:
[`docs/pa45-complete-self-hosting-release.md`](../docs/pa45-complete-self-hosting-release.md)
and [`docs/pa45-frontend-acceptance-release.md`](../docs/pa45-frontend-acceptance-release.md).
The source profile is Rust 1.98.0 across editions 2015–2024 on Linux x86-64.

## Carried requirements

Every unit and requirement row originally carried from PA25–PA37 has been
closed and released in its owning assignment; `assignments.json` records empty
deferred and carried lists across PA25–PA37 and PA46.

## Required implementation

Complete feature census, cross-feature corpus, debug locations and scaling.

Include the complete required upstream core/alloc/std and real-crate acceptance
graph, not only isolated language fixtures. PA46 combines the former PA37 baseline and PA45 integration checks.
See the [numbering guide](../docs/assignment-order.md) for the previous order.

The `complete-self-hosting` unit is PA46's self-hosting gate: criteria F1–F4 of
the [full self-hosting plan](../docs/full-self-hosting-plan.md).

- **F1:** the recorded sysroot configuration and the declared profile.
- **F2:** RustGM-compiled host tools.
- **F3:** stage 1 builds every RustGM package, including `dev/backend-bridge`.
- **F4:** stage 1 runs every active suite and builds the upstream graphs, and
  stage 2 is identical.

Each stage remains one strict whole-graph session.

The maintainer implements compiler responsibilities in `dev/src/` and introduces
typed interfaces before text views. Follow [spec.md](../spec.md), the pinned Rust
Reference and CPPGM's efficient representation principles. Parse once, retain
completed facts and avoid speculative or repeated whole-graph work. The compiler
implementation remains idiomatic safe Rust; strict Clippy all/pedantic and the
syntax-aware file/architecture audit are required.

## Tool surface

Extend the existing `dev/rustgm --emit-lowir` view and explicit crate-build interfaces.
Earlier views remain available. Freeze deterministic ordering, diagnostics,
source/configuration identities and any new build-summary text contract before
activation. Whole-library acceptance includes actual linked execution through
the configured CPPGM backend; text output alone is insufficient.

## Tests to develop with the reference

- All previous stages.
- Round trips.
- No stubs.
- Deterministic output.
- Performance.
- Upstream library and crate acceptance.
- Full self-hosting.

Place each fixture in the earliest assignment owning all features it exercises.
Keep original upstream bytes, attribution and checksums. Declare expected outcomes
before generating oracles; use pinned rustc independently and retain negative
controls. Register the complete selected dependency graph and native consumers,
not just reducers or successful submodules. Never hand-edit generated references.

## Completion and review

Publish the semantic/lowering boundary, nonempty `tests/manifest.json`, text
formats and generated references together after independent outcome review.
Until then, this assignment must fail explicitly and stays outside pass totals.
Run affected focused source/native controls during development. At publication,
run the required coherent checkpoint checks from
[TESTING_AND_REFERENCES.md](../TESTING_AND_REFERENCES.md), including prior active
suites, strict Clippy, file/architecture audits, harness checks and affected
performance measurements. Use the resource/storage guards and scoped cleanup.
Do not activate a stage merely because a reduced example or an empty suite passes.
