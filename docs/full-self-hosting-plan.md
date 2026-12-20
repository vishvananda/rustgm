# Full self-hosting: the plan after PA37

Adopted 2026-12-03 by the user, with all five recommendations in
[Decisions](#decisions-needed) accepted. It re-examines PA38–PA45 against
CPPGM's rule: compile everything ourselves, and never reimplement the
library. The PA38 detail is in the [PA38 plan](pa38-plan.md).

Applied in the same change:

- the `assignments.json` and `assignment-plan.json` records, with the new
  units `host-tools` and `complete-self-hosting`
- the PA34, PA38, PA39 and PA45 handouts
- the roadmap, the work order and the acceleration plan's close-out row
- `AGENTS.md`
- `panic = "abort"` in the release profiles of `dev/Cargo.toml` and
  `student/Cargo.toml`

## The short version

1. **CPPGM compiles every translation unit itself, including the standard
   headers it includes.** The host only links, supplies the prebuilt runtime
   (libstdc++, libc, libgcc) and supplies the hosted configuration. Its
   self-hosting builds every tool with the self-built compiler and runs every
   assignment through them (`cppgm-assignments-release/pa34/README.md`).
2. **RustGM already follows the rule for the library, and goes further.** It
   compiles original core, alloc and std from source.
   - Rust has no stable ABI, rustc's metadata is private, and RustGM's
     `repr(Rust)` layouts differ from rustc's. So a prebuilt Rust std cannot
     be linked the way CPPGM links libstdc++.
   - Prebuilt code is allowed only behind the C ABI: libc, libgcc and crt, as
     in CPPGM.
3. **The plan after PA37 breaks the rule in three places.**
   - PA34 compiles build scripts with the host rustc.
   - The PA38 draft compiled macro crates and a loader with rustc.
   - PA39 inherits both.

   The roadmap says a RustGM-hosted build-tool chain "belongs to
   self-hosting" (`docs/library-bootstrap-roadmap.md:229-233`), but PA37
   excluded it and no unit owns it.
4. **PA37 is not yet a real build of RustGM.** The criteria in the next
   section fix that:
   - Its sysroot configuration is hand-written. In particular, libc is
     compiled without the `rustc-dep-of-std` feature that std selects.
   - It builds in the abort profile, while RustGM's own Cargo profile (and so
     the stage-0 seed) uses unwind.
   - Its ladder stops at PA24.
5. **Separate compilation is not required for this.** Each host tool can be one
   whole-graph session, the way PA37 already works. Size separate compilation
   with the export census first.

## The rule

- **RustGM compiles every Rust crate in a graded build.** That means:
  - target crates
  - the sysroot, from original source
  - build scripts
  - procedural-macro crates
  - everything any of them depends on
- **Libraries are original and unmodified:**
  - core, alloc, std and the rest of std's graph
  - `proc_macro`, with `rustc-literal-escaper` 0.0.8
  - `test`, with `getopts` 0.2.24
  - `panic_unwind`
  - every crates.io package

  RustGM supplies only what rustc supplies itself: the proc-macro bridge's
  server half, the proc-macro table and test harness it generates, entry
  points and builtins.
- **The host supplies what g++ supplies to CPPGM:**
  - the link driver, crt objects, libc and libgcc (128-bit builtins today,
    the unwinder after PA40)
  - the hosted configuration, recorded from the pinned toolchain as data: the
    target cfg, plus the features and build-script outputs of the sysroot's own
    graph
- **The pinned rustc and Cargo have only these roles:**
  - The stage-0 seed, like CPPGM's g++-built seed.
  - Test oracles.
  - The source of the hosted configuration.
  - Cargo plans the graph and never compiles in a graded build.

## Where the current plan departs from it

| Place | Today | Change |
| --- | --- | --- |
| PA34 build scripts | Compiled by the pinned host rustc (`pa34/README.md:28-30`, `docs/pa34-build-script-contract.md:49-51`); the graded driver calls bare `rustc` (`scripts/grade_pa34_driver.py:40-45`) | RustGM compiles and runs them; rustc remains the oracle |
| PA38 draft | A rustc-built macro crate loaded by a rustc-built server that needs `RUSTC_BOOTSTRAP` and an unsafe `dlopen` | Withdrawn. RustGM compiles original `proc_macro`, the macro crate and the bridge's server half into one host executable |
| PA39 | serde_derive's graph built through PA34's host split (`pa39/README.md:17-20`) | RustGM compiles serde_derive, syn, quote, proc-macro2 and unicode-ident |
| PA37 sysroot configuration | Hand-written cfgs (`pa37/configuration.json:2-9`); `STD_ENV_ARCH` set directly (`scripts/build_self_hosting.py:21`); libc compiled `no_std` rather than `no_core` because `rustc-dep-of-std` (`library/std/Cargo.toml:35-37`) is never selected | Plan the library workspace as Cargo does for build-std. Record its build-script outputs from the pinned toolchain |
| PA37 profile | Abort profile, though `dev/Cargo.toml` declares no panic strategy, so Cargo and the seed use unwind | Make the declared profile and every stage agree (decision 3) |
| PA37 ladder | PA1–PA24 by default (`pa37/README.md`) | Every active suite through stage 1, as CPPGM's PA34 runs every assignment |

## What full self-hosting means

Four criteria, in order. They extend PA37's strict whole-graph build, where
stages 1 and 2 produce byte-identical native artifacts at `-O3`.

| # | Criterion | Exit |
| --- | --- | --- |
| F1 | Real configuration | The sysroot's features and cfgs come from planning `library/Cargo.toml` with the pinned Cargo, plus build-script outputs recorded from the pinned toolchain. The seed and both stages build with the profile `dev/Cargo.toml` declares. No hand-written sysroot cfg remains |
| F2 | Host tools | RustGM compiles and runs every build script and procedural-macro crate in the PA34–PA39 graphs. No rustc compiles anything after stage 0 |
| F3 | Every RustGM package | Stage 1 builds `rustgm` and `dev/backend-bridge`: a build script, the C FFI and the pinned CPPGM library through `cc`. The self-built in-process compiler passes the PA1–PA24 ladder |
| F4 | Complete toolchain | Stage 1 passes every active suite: text, consumers, build-driver, host-tool, native and self-hosting. Stage 2 is byte-identical to stage 1. Stage 1 also builds the PA35, PA36 and PA39 upstream graphs |

F1–F4 become PA45's self-hosting gate, beside its carried requirements.
Decision 4 (2026-11-20) is unchanged: each stage is one strict whole-graph
session.

Deliberately outside the definition:

- **Separate compilation.** See [Separate compilation](#separate-compilation).
- **Debug information**, which PA45 already carries.
- **RustGM's own Rust test harness built by RustGM.** CPPGM's inception does
  not build its tests either. It becomes possible once `test` and unwinding
  work.

## Changes by assignment

| PA | Change |
| --- | --- |
| 34 | Its released finite contract stands. Its rule that build tools use the host toolchain ends. RustGM-compiled build scripts move to PA38, and the handout points there |
| 37 | Stays released as the first rung. F1 and the F4 ladder extension are new units |
| 38 | Retitled "Host tools and procedural macros". New unit `host-tools`: F1's configuration, and build scripts compiled and run by RustGM, starting with PA34's driver script and proc-macro2's. Unit `proc-host`: original `proc_macro`, one host executable per macro crate, bang macros; design in the [PA38 plan](pa38-plan.md) |
| 39 | serde_derive's whole graph compiled by RustGM; derive and attribute application as planned |
| 40 | Off the self-hosting path if decision 3 keeps the abort profile. Afterwards, macro hosts switch to unwind for exact panic messages |
| 41, 42 | Only what the F-graphs demand, as the existing rule already requires; the rest stays closure work |
| 43, 44 | Unchanged, after the above |
| 45 | The F1–F4 gate plus its carried requirements. The default `make inception` ladder becomes every active suite |

The acceleration plan said PA38–PA44 "none blocks self-hosting" and should run
after M5. Under this rule PA38 is on the path and starts now.

## Separate compilation

The decision below describes PA38–PA45. [PA46](../pa46/README.md#separate-compilation)
extends the PA32 reader to installed hosted libraries and Cargo archives.
The hosted export census covers checked templates, privacy and native
instances. Consumer-local symbols separate specializations. PA37 and
the original host-tool source-graph sessions continue to work as before.

- **At the time of this plan.** Only `core` is compiled separately, and only for `no_std`
  consumers (PA32's `standalone-core`). PA33 and PA36 qualified whole-graph
  sessions, although the PA33 handout asks for an alloc artifact
  (`pa33/README.md:8-10,29-31`). A source client must be `no_core` or `no_std`
  over `core` (`dev/src/resolve/bindings/client.rs:196-206`).
- **Census status.** The declaration census covers the pinned alloc and std
  graphs. Alloc checked 133,157 declarations and reported three language-role
  refusals for `Box`, `Global` and `String`. Std checked 169,408 declarations
  and reported 50 refusals, including 29 static storage rows. The std preflight
  also reports the edition-sensitive `rustc_deprecated_safe_2024` transport
  requirement. [Run the census](../pa31/tests/README.md).
- **Duplicate instances.** CPPGM's LowIR has weak definitions but no COMDAT.
  RustGM emits every definition strong and names consumer instances
  `{providerSymbol}.i{index}` (`dev/src/lower/linkage.rs:99-105`). That name can
  collide with the provider's own instances, and no test checks it.

Decision: F2 builds each host tool as one whole-graph session, cached by the
identity key the host graph already computes (`scripts/host_graph.py:96-99`).
Extend the census to checked body and instance transport before choosing a
separate compilation design. The acceleration plan's C1 reduces the cost of
whole-graph builds by typing and proving only the dependency bodies a consumer
demands.

If the census shows strict transport for std is too large, the C++-style
alternative is to re-read dependency source per consumer, as headers are. The
current rules forbid that (`docs/library-bootstrap-roadmap.md:109-113`), so it
would be a separate decision then.

## Gaps in earlier assignments

This work will expose missing features and tests in earlier assignments,
because it builds real graphs (build scripts, `proc_macro`, proc-macro2, syn,
the backend bridge) that no earlier suite compiled. Treat each gap as that
assignment's work:

- Implement the feature and put its fixtures in the earliest `paN/tests/` that
  owns every feature they use.
- Rerun that assignment's suite, and update its unit or requirement row.
- A released assignment, or one closed at a finite contract, takes the new
  fixtures. Rerunning its suite is part of the change.
- A gap is never waived or deferred past the graph that needs it. The F-gates
  count it as failing until it is fixed.

## Order

| Step | Work | Can start |
| --- | --- | --- |
| 1 | F4 ladder: run every active suite through the PA37 stage 1 and fix what fails | Now, alone |
| 2 | PA38 `host-tools`: F1 configuration, build scripts compiled and run by RustGM | Now |
| 3 | PA38 `proc-host`: original `proc_macro` and its dependency, host executables, bang macros | After step 2's std host graph |
| 4 | F3: `dev/backend-bridge` built by stage 1 | After step 2 |
| 5 | Export census for alloc and std | Now, alone |
| 6 | PA39 serde_derive | After step 3 |
| 7 | PA40–PA44 as demanded, then PA45 | After step 6 |

## Decisions needed

| # | Decision | Recommendation | Why |
| --- | --- | --- | --- |
| 1 | Adopt the rule: RustGM compiles every Rust crate in a graded build; the pinned rustc is seed, oracle and configuration source only; Cargo only plans | Yes | It is CPPGM's approach. It removes the PA38 `RUSTC_BOOTSTRAP` build, the unsafe loader exception and the rustc metadata problem |
| 2 | Make F1–F4 PA45's self-hosting gate, including F3 (the backend bridge) | Yes | It matches CPPGM's PA34 and covers every package RustGM owns. F3 also yields a self-built compiler without the 754 MB LowIR text hop |
| 3 | Profile: declare `panic = "abort"` in RustGM's Cargo profiles so the seed and every stage agree, and leave unwinding to PA40 | Yes | RustGM's production code is lint-forbidden from panicking and never catches a panic, so abort changes no behaviour. The alternative puts all of PA40 on the self-hosting path. Cargo ignores the setting for tests, so the maintainer harness is unaffected |
| 4 | Separate compilation is not a prerequisite; run the alloc and std census first | Yes | Whole-graph host tools are correct today. The transport size is unmeasured, and `AGENTS.md` parks transport work until a census sizes it |
| 5 | Retitle PA38 "Host tools and procedural macros", owning RustGM-built build scripts as well | Yes | Build scripts and macro hosts share one pipeline: host executables built by RustGM over the std graph |
