# PA34 fixture ownership

`spec/crate-preludes/` freezes20 independently checked source host/guest outcomes
(11 accept,9 reject) for crate-owned authored selectors, last replacement,
invocation-crate macro fallback, own gates, isolation, editions and methods.
Its manifest lists every input and retains the refuted opaque identity prediction
and separate successor. Candidate/private qualification is pending; ordinary
PA24 bootstrap and full source-library publication stay separate requirements.


The finite contract includes `build-editions` and `host-graph-closure`.
`tests/units/build-editions.json` (composed into
`tests/manifest.json`) grades 70 Rust 2018/2021/2024 edition cases under
`tests/grading/`, and `tests/build-driver/` is executed by
`scripts/grade_pa34_driver.py` (invoked by `make -C pa34 test`) to verify host
`build.rs` execution, generated `OUT_DIR` source, `cargo::rustc-cfg` /
`cargo::rustc-env` propagation, mixed 2021/2024 crates, and deterministic
replay. See
[pa34-build-editions-release.md](../../docs/pa34-build-editions-release.md).

In [the opaque return cases](grading/opaque-editions/), compare
`receiver-hidden-only` with `trait-hidden`. The inherent method depends on
the edition. The trait implementation can capture the receiver in both
editions. The paired `trait-escape` cases reject use after the receiver
leaves scope.

`spec/removed-library-features/outcomes.json` declares37 metadata-only outcomes
for the actual std removed-feature payload and its precise Rust1.98 grammar,
staged_api gate, repeated-attribute combination, root ownership and feature
request fallback. Typed cold records remain distinct from API policies. Every
source is listed and hashed; runtime, full std artifacts and PA34 activation
remain required. All37 independent and candidate outcomes pass, together with the existing36
loader outcomes and744 PA24 references. Private controls and full qualification
remain pending after the local private build exceeded its feedback budget. The original four import harness failures and their repaired
observations are preserved without fixture/status changes.

`spec/panic-runtime-marker/outcomes.json` retains seventeen qualified source
outcomes and predeclares nineteen `needs_panic_runtime` extension outcomes for
the actual panic-abort/std loader identities. Each root pays its
own feature before session aggregation. Form, duplication, placement and ordinary
profile opponents remain checked; bits1/2 travel in the existing closed loader
envelope with private producer/roundtrip/compact-width controls. Every input is
listed and hashed there. Runtime hooks, linking and full std artifacts remain
required.

`spec/absolute-source-macros/outcomes.json` declares fifteen source outcomes
for real source-core/guest absolute macro paths and same-session reexports.
Edition, kind, privacy and ordinary-profile opponents remain explicit. Two
driver controls retain the imported-metadata boundary. Every source and the
case table is listed and hashed there; no external macro transport or library
artifact qualification is claimed.

`spec/target-tls-query/outcomes.json` declares fifteen source outcomes for the
fixed Linux x86-64 `target_thread_local` fact and its separate
`cfg_target_thread_local` permission. Missing gates, literal/captured macro
origins, storage permissions and target-fact override denials remain separate.
Every source and the case table is listed and hashed there; compact capability
counts and widths have private controls. These packets are unqualified drafts
and leave full std acceptance and PA34 activation required.

`spec/crate-artifact-attributes/outcomes.json` declares checked builtin output
metadata, explicit PA34 source binary/library overrides and guest rlib admission.
Malformed forms, omitted unsupported artifact selections and the frozen ordinary
executable profile have separate declared opponents. No rustc rlib is published.

`spec/guest-editions/outcomes.json` declares mixed-edition bring-up guest inputs:
crate roots, modules, includes, distinct edition preludes and macro definition
tokens. An optional `NAME@EDITION=ROOT.rs` guest input leaves the host and every
other guest's edition unchanged. PA34 and full std acceptance remain planned.

`stdlib-graph-outcomes.json` records original pinned core/alloc/std planning with
explicit abort target profiles, authenticated registry/local sources and complete
unit settings. `spec/legacy-stdlib-editions/contract.json` declares import and
pattern-fragment opponents for Rust 2015/2018 target dependencies. All four
pinned rustc metadata observations match. These editions remain required compiler
work; no library build is implied by the planning observations.

`stdlib-course-profile-outcomes.json` records the same graphs re-planned under
RustGM's fixed profile; it pins the original observations as its base.
`spec/stdlib-unit-graphs/` keeps both sets of raw, hash-authenticated unit graphs
for the [target unit executor](../../docs/parallel/target-unit-executor.md).

`foreign-edition-outcomes.json` declares 32 paired source outcomes and 13 native
outcomes for extern blocks, member safety and supported linkage attributes.
These [development controls](../../docs/pa34-extern-editions.md) pass independent
and focused candidate qualification. They do not enable the Rust 2021 driver
profile or establish assignment acceptance; combined checkpoint qualification
remains required before publication.

`temporary-edition-outcomes.json` predeclares 20 source and 18 native outcomes
for tail and if-let temporary scopes, unchanged scope controls and opposing
borrow lifetimes. Independent Rust and focused candidate source/native
qualification pass; combined checkpoint qualification remains required.
Native assertions check the actual destructor trace in each edition. See the
[temporary scope checkpoint](../../docs/pa34-temporary-editions.md).

Required families: per-crate editions; feature and dependency resolution; host versus target artifacts; build script outputs; reproducible build provenance.

`spec/host-manifest-lints/contract.json` predeclares six pinned Cargo outcomes
for host lint levels, priority overrides and custom cfg expectations. The host
task and dependency-DAG executors retain these policies in their actual compiler
commands; unknown tools, unresolved workspace inheritance and unstable manifest
policy remain explicit failures. The original selected libc build script is the
first unchanged std-graph host consumer; its 27 directive lines are predeclared
from the source. Target libc and std compilation remain required.
Its `original_std` contract adds all eight original std-script directives, the
complete package inventory pin and the explicit abort-target/unwind-host context.
The public-dependency request preserves target edges while unsupported host-edge
modifiers still fail before any process is launched.

`legacy-edition-outcomes.json` freezes 100 pinned rustc outcomes for Rust
2015/2018 rules, declared before execution, with 82 RustGM expectations
(accepted, rejected, typed fence or the 2021 outcome). `dev/tests/legacy_editions.rs`
runs each through the CLI. The six mixed-edition macro cases now run through
macro metadata; their `rustgm` column is amended to the matching outcome (see the
[macro metadata consumer](../../docs/parallel/macro-metadata.md#consumer-import)).
See the [legacy edition checkpoint](../../docs/parallel/legacy-editions.md).

Follow the [owning brief](../README.md) and
[library bootstrap plan](../../docs/library-bootstrap-roadmap.md).
Declare independent outcomes before creating text references. Register every
input in a nonempty `manifest.json` when the stage is ready for activation;
no undiscovered fixtures or empty-suite success. Preserve upstream checksums,
configuration/build provenance and linked native output evidence.

`never-edition-outcomes.json` declares sixteen paired source outcomes, twelve
local native outcomes and four independently checked cross-edition macro native
outcomes. All hypotheses match pinned rustc. The candidate implementation and
its focused qualification are in development; no driver profile is activated.

`opaque-edition-outcomes.json` freezes 32 local source outcomes and eight
cross-edition macro outcomes against pinned rustc, with 28 accepted native
programs. The candidate has matching source/lowering outcomes and native results;
its macro controls install exact token origins without claiming external macro
metadata transport. See the [return capture development record](../../docs/pa34-return-editions.md).
Full release and performance qualification remain pending; PA34 stays planned.

`driver-edition-outcomes.json` records the focused explicit 2021/2024 source-option
checkpoint, qualified in 40271012369. The existing typed edition preserves cfg
and UB inputs; option order and unknown editions have actual CLI controls. A
genuine no_core provider still fails the existing Rust2024 metadata-profile guard
under 2021 without writing an artifact. This source option does not activate
PA34, general edition orchestration or Rust2021 source metadata publication.

The [named opaque source packet](spec/named-opaques/README.md) owns the checked
std TAIT prerequisite. Inputs: `spec/named-opaques/README.md`, `spec/named-opaques/backtrace-shaped.rs`, `spec/named-opaques/borrow-cannot-be-static.rs`, `spec/named-opaques/bound-violation.rs`, `spec/named-opaques/cases.tsv`, `spec/named-opaques/consistent-defining-bodies.rs`, `spec/named-opaques/distinct-alias-identities.rs`, `spec/named-opaques/empty-list.rs`, `spec/named-opaques/foundation.rs`, `spec/named-opaques/generic-remapping.rs`, `spec/named-opaques/guest-foreign.rs`, `spec/named-opaques/guest-missing.rs`, `spec/named-opaques/guest-own.rs`, `spec/named-opaques/host-no-request.rs`, `spec/named-opaques/inconsistent-defining-bodies.rs`, `spec/named-opaques/lifetime-remapping.rs`, `spec/named-opaques/missing-request.rs`, `spec/named-opaques/nested-splitpaths-shaped.rs`, `spec/named-opaques/nongeneric-defining-argument.rs`, `spec/named-opaques/nonopaque-alias.rs`, `spec/named-opaques/nonpath-payload.rs`, `spec/named-opaques/outcomes.json`, `spec/named-opaques/provider.rs`, `spec/named-opaques/repeated-last-attribute.rs`, `spec/named-opaques/same-crate-renamed-path.rs`, `spec/named-opaques/setup.rs`, `spec/named-opaques/simple.rs`, `spec/named-opaques/unauthorized-body.rs`, `spec/named-opaques/unconstrained-authorization.rs`, `spec/named-opaques/unknown-path.rs`, `spec/named-opaques/word-payload.rs`, `spec/named-opaques/wrong-placement.rs`.
