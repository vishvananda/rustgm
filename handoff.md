# RustGM handoff · 2026-12-20

Resume on **`real-crate-fixes`**. At recovery, `65c2bf02e` was 480 commits
ahead of remote `main` (`8119c23d1`), with none behind. The five projects in
[step 10](docs/cargo-builds-plan.md#steps) have all reached real Cargo.
The compiler now installs the sysroot and reuses compiled dependencies
(`33fe7ce01`). The backend is now urustc v0.15.1, ABI 6. PA46 is still
a draft.

The local restart guide is `obj/parallel/recovery-20261220/README.md`.
It points to the captured Cargo invocations, reducers, outstanding changes
and a source comparison with v1sol. Check `git worktree list` and each
tree's status before integrating. Several trees were still in use.

## Resume in this order

1. **Keep the corrected lifetime cases in the regression set.**
   The integration branch now includes the scoped call and implicit drop
   checks in `de1468f41`. See PA24's `scoped-captures`, `opaque-drop` and
   `producer-consumer` and PA26's hosted producer and consumer cases.
   The older dangling captures live in `context-hole-lifetimes`.
   Keep the tracing experiments in the detached `~/rustgm-integrate`
   tree separate from production changes.
2. **Check the next failures in the real projects.** Reduce each issue
   against pinned Rust, add positive and negative fixtures in the earliest
   owning assignment and check the original unit after the fix. Inspect
   the existing branches first. Their histories include copies of changes
   already on the integration branch.

   | Project | Where to resume |
   | --- | --- |
   | Cantrip | The Rayon and tract-data fixes are in, along with temporary cleanup and macro alignment (`515670fdd`, `e88621931`). Check the indexed move in tract-linalg and the next run in `~/rustgm-cantrip-dec19`. |
   | Ironsmith | The reader and fold fixes (`9835ebbea`, `bd9b126fd`) reach `effects/chain_splitting/recognition/core.rs`. Check the nested factory with an explicit input lifetime and the negative case returning an input as static. |
   | Vizier | The fallback lifetime and callable dependency fixes (`8f9d88fe4`, `9a7ca88ad`) are in. Check the snapshot `43dd8649cb` test run in `~/rustgm-coherence-dec19`, then verify the current checkout separately. |
   | Ironspark and Oracle Grammar | Both passed on earlier compilers. Include both in the clean rerun. |

3. **Run all five on one compiler.** Use `make toolchain` and guarded
   `scripts/cargo_acceptance.py --compare-rustc` with fresh target names.
   Preserve project files, lockfiles and local edits. A replay of a single
   unit cannot establish workspace or test success.
4. **Compare v1sol** in `~/work/v1sol` from the import cutoff
   `00b4b4f4`. Review source changes separately from urustc backend work.
   Measure the missing optimizations on frozen inputs and repeat acceptance
   after integrating them.
5. **Qualify PA46 and publish only after the gates pass.** Rework the
   held release draft `39a99c3dc` against the actual candidate. Its 109-row
   inventory, backend version and whole-graph description are obsolete.
   Include the current grader, hosted regressions, student export,
   consumers, self-hosting and independent checks. Run
   `make integration-check` on the final tree before publishing to main.

<details>
<summary>Historical handoff from 2026-12-19, including earlier worktree and reducer locations</summary>

The status, priorities, resource figures and proposed branch operations
below are historical. Use the current checkout and controller for those.

The previous handoff (2026-12-09) described the compiler before its frontend
was replaced: `git show 93090dee4:handoff.md`. Its paths under
`dev/src/lower/` and `dev/src/sema/` no longer exist.

Paths below that start with `tools/` are under `obj/handoff-20261219/`, which
also holds the reductions, logs and triage history. It is pinned but not
committed, so it exists only in this checkout.

## Where things stand

- **`origin/main` is `8119c23d1`**, and nothing from this effort is pushed.
  All work is on the local branch `real-crate-fixes`, 155 commits ahead
  and none behind.
- **PA1–PA45 are implemented.** PA45 was released on 2026-12-10, and the
  current frontend was imported on 2026-12-15 (`bf34ffa25`).
- **The goal in progress** has three parts, and none is finished:
  1. Build ironsmith, ironspark, vizier, cantrip and oracle-grammar with
     RustGM under real Cargo.
  2. Release PA46, in which `rustgm` itself accepts rustc's command line.
  3. Push the result to `main`.
- **Backend.** This snapshot used urustc v0.15.0 and its LowIR library at ABI 6.

## What to do next

In this order:

1. **Close the closure soundness hole** (first entry under
   [Open problems](#open-problems)). RustGM accepts programs that rustc
   rejects with E0597, and this branch accepts seven forms that `main` rejects.
   Do not push until at least those seven are rejected again.
2. **Finish `wip/imported-projection-alias`.** It is written to fix the `sha2`
   error that stops 19 targets, all 12 of ironspark's among them, and nothing
   is known to fail with it. It needs a build on the current head and the checks its commit
   message lists.
3. **Fix the other frontend errors that stop the projects**, largest group
   first, from the table under [Real projects](#real-projects).
4. **Run the five projects under real Cargo.** Build a toolchain from the
   head with `make toolchain`, then run
   `scripts/cargo_acceptance.py NAME=PATH`. vizier, cantrip and ironsmith have
   never been run this way.
5. **Qualify and release PA46** from `pa46-release-held`.
6. **Rebase, run `make integration-check`, and push.**

## Real projects

The probe compiles each workspace target and its dependencies to LowIR in one
session. It does not build native objects or link. These results come from the
final compiler, `835cdca96`:

| Project | Compiles | Fails |
| --- | --- | --- |
| vizier | 6 | 22 |
| cantrip | 3 | 22 |
| oracle-grammar | 1 | 2 |
| ironspark | 0 | 12 |
| ironsmith | 5 | 72 |
| **Total** | **15** | **130** |

Each failure stops at the first error, so fixing one can expose another:

| Targets | Where | Error |
| --- | --- | --- |
| 46 ironsmith | `erased-serde` 0.4.9 `de.rs:1322`, an impl for `&mut (dyn SeqAccess<'de> + '_)` | overlapping trait implementation headers require coherence proof |
| 20 cantrip | `cantrip-mechanics/src/select.rs:405`, a nested closure that calls another closure | required lifetime does not outlive its target |
| 12 ironspark, 4 ironsmith, 3 vizier | `sha2` 0.11.0 `block_api.rs:39` | incompatible types; fix parked on `wip/imported-projection-alias` |
| 12 ironsmith | `ironsmith-core/src/filter_model.rs:2669`, the derived `Deserialize` for a large struct | destruction plan budget exhausted |
| 6 vizier, 2 oracle-grammar | `ron` 0.8.1 `parse.rs:499` | incompatible types; half fixed on `wip/fold-closure-error-type` |
| 6 vizier | `bytes` 1.12.1 `bytes.rs:574`, a raw pointer compared with a reference | trait obligation requires an unambiguous matching assumption or implementation |
| 5 ironsmith | `zerocopy` 0.8.48 `util/macro_util.rs:888` | trait obligation requires an unambiguous matching assumption or implementation |
| 4 vizier | `vizier-content-magic/src/artifact/catalog_adventure_keywords.rs:49` | field access requires a known aggregate type |
| 3 ironsmith | `logos` 0.16.1 `lexer.rs:46` | required lifetime does not outlive its target |
| 2 vizier | `vizier-engine/src/damage_interception.rs:75` | projection inputs require completed inference |
| 2 ironsmith | `wasm-bindgen` 0.2.120 `sys.rs:128`, `type JsOption<T>;` inside a macro's input | `type`s inside `extern` blocks cannot have generic parameters |
| 1 vizier | `vizier-search/src/ensemble.rs:118` | associated projection inputs remain unresolved |
| 1 cantrip | `cantrip-rules/src/cast/payable.rs:828` | trait obligation requires an unambiguous matching assumption or implementation |
| 1 cantrip | `cantrip-oracle`, a macro's `include` | constant execution storage limit exceeded |

- **`bytes` and `wasm-bindgen` are not regressions.** `main` rejects both
  forms. The `bytes` reduction is in
  `obj/handoff-20261219/reductions/pointer-comparison/`. For `wasm-bindgen`,
  the check from `48b96103a` should not apply to an extern block that an
  attribute macro still has to expand.
- **Every macro host these projects need now builds.**
- **Real Cargo has been tried on two projects only**, with an older compiler
  (`0b539d271`): ironspark built 29 units and failed 1, oracle-grammar built 33
  and failed 2. The three errors they hit have since been fixed; neither was
  rerun. Reports: `obj/handoff-20261219/acceptance/`.
- **phase-rs was on the original list and has never been tried.** This machine
  has some of its build output but no source checkout that I could find.
- **To replay a project:** `scripts/cargo_probe.py build NAME --compiler PATH`,
  through the storage wrapper. The names are `ironsmith`, `cantrip-20261218`,
  `ironspark-20261218`, `vizier` and `oracle-grammar`. Group the errors with
  `LOGS=FOLDER tools/errsum.py NAME ...` and find a source line with
  `tools/where.py`.

## PA46

- **Done:** the driver (plan steps 1–8 of
  [the Cargo builds plan](docs/cargo-builds-plan.md)), the suite
  (`make test-pa46`, 109 rows) and the PA45 ladder entry `cargo:pa46`.
  The suite passed 109/109 in the suite agent's tree, and again inside a
  student export with `verify_assignment pa46 --mode full`.
- **Release commit, held:** branch `pa46-release-held` (`39a99c3dc`). It holds
  the release record and every status edit, with its qualification and
  acceptance tables marked PENDING. Do not integrate it until they are filled.
  First rebase it onto the branch in `.claude/worktrees/agent-ac5e60cada38407ee`,
  then re-cut its table of gaps with
  `python3 obj/handoff-20261219/tools/gap_table.py --apply`. That script reads
  and edits that worktree.
- **Qualification still to run**, on a release build:
  - `make all`
  - `make test-pa46 PA46_ARGS=--fresh-oracle`
  - the PA38 and PA39 suites
  - the consumers
  - `make inception`
  - the independent suites
  - `make test-upstream` (`third_party/sources.json` changed)
  - `make test-debug`
- **Reusable inputs** are in
  `.claude/worktrees/agent-ac5e60cada38407ee/obj/`: `toolchain`,
  `oracle-cache/pa46`, `pa46/vendor`, `rust-src` and `vendor-crates`.

## Evidence

The last compiler change is `835cdca96`. `6f4b601f3` adds only reference
receipts. Logs are in `obj/handoff-20261219/logs/final/`.

| Check | Compiler | Result |
| --- | --- | --- |
| `make integration-check` | `6f4b601f3` | 56 of 56 parts passed |
| `scripts/check_layout.py` | `6f4b601f3` | passed |
| Consumers PA32, PA33, PA35, PA36 | `835cdca96` | 18/18, 23/23, 12/12, 14/14 |
| PA46 workspaces | `5adf3ce28` before its rebase | 7/7 |
| PA46 suite, all 109 rows | `00a94bd67` | 109/109; not rerun on the head |

Not run on the head: a release build, the PA37-PA39 suites, `make inception`,
the independent suites, `make test-upstream`, `make test-debug` and the hosted
manifests other than PA27.

## Open problems

Reduction paths are relative to `obj/handoff-20261219/reductions/`.

### Wrong acceptances

- **Closure soundness hole.** When a closure body fixes a type its creator
  left open, a borrow that dies too early is accepted. The final compiler
  accepts 18 forms where rustc gives E0597: `fold`, `apply`, `move` closures,
  pushes into a captured list and assignments into captured storage.
  - **`main` accepts 11 of the 18.** The other seven are new on this branch:
    `fold`, `fold` through a trait, `apply`, a `move` closure, and the `apply`
    variants e8, e9 and e19. `main` also rejects the valid counterparts of
    e8, e9 and e19, so undoing the branch's change is not a fix. `4def574b5`
    is the suspected commit; nobody has bisected it.
  - Branch `wip/closure-hole-soundness` (`fd9c0837e`) rejects 15 of the 18,
    including all seven new ones. It still accepts three assignment forms (e7,
    e16, e17) and wrongly rejects a valid nested closure
    (`e5-nested-closure-ok.rs`), so it must not be merged as it is. Its commit
    message has the diagnosis.
  - Reductions: `closures/hole/`, `closures/next/`. The verdict table is
    `closures/next/verdicts-db4d3652c-and-wip.txt`, and
    `closures/next/verdicts-main-vs-db4d3652c.txt` compares `main`. The final
    compiler gives the same verdicts as `db4d3652c` on all of them.
    `tools/closure-verdicts.py NAME=COMPILER ...` regenerates it.
- **E0276 not reported.** An impl method that omits the trait's `Self` bound
  may write the selected type directly. `pa46/member-spelling/t2.rs` is
  accepted in every mode and `t1.rs` in driver mode. Next: base the rule on
  the trait method's bound in `select_promise_arguments` (`conformance.rs`).
  The current check also counts spellings without comparing their positions.

### Wrong rejections

- **ron `parse.rs:499`**, "incompatible types". Branch
  `wip/fold-closure-error-type` (`32d3feef4`) fixes one of two causes. What is
  left is a closure that captures `Result<bool, ?E>` by value before `?E` is
  known. Reductions: `ron/`.
- **sha2 0.11.0 `block_api.rs:39`**, "incompatible types", which
  stops 19 targets. Branch `wip/imported-projection-alias`
  (`5a65d68b5`) fixes it and has not been built on the current base. On an
  older base it took ironsmith-card-source all the way to LowIR.
- **Projections on `&T`, tuples and arrays** are rejected:
  `digest/structural-subjects/`.
- **time 0.3.55 with `formatting`**, at `iso8601/adt_hack.rs:83`: "cannot move
  a non-Copy constant value". Branch `wip/early-generic-copy` (`4daf7d34e`)
  holds an attempt that has been neither built nor tested. Reductions:
  `time/early-generic-copy/`.
- **A captured store through a selected impl**, `kept = Opt::Some(x.conv())`,
  in course mode: `ring/w/w5-captured-store.rs`. A wider rule accepted it and
  broke the `pa33/vec` consumer.
- **A result settled by a later impl:** `closures/gathered/` and
  `closures/hosted/h8.rs`.
- **`map_or("", ..)`** fixes the type to `&'static str`: `closures/core/q2.rs`.
- **Four more valid closures:** `e3-call-ok.rs`, `e6-local-ref-ok.rs`,
  `e13-argument-ok.rs` and `e14-resumed-projection-ok.rs` in
  `closures/next/adv/`.
- **From the gist**, in `time/gist-open/`: `#[$p]` with a captured path,
  `$p! {}` as a statement, `pub(crate) use` of a `macro_rules!` macro, and
  constant field access through an unsized view. The gist's own project
  (Finite) has never been built with RustGM.
- **Not rechecked since the closure commits:** `closures/next/a1.rs`,
  `a3.rs`, and `pa46/closure-gap-a/g1.rs`, `g3.rs`.

### Hosted manifests

`make integration-check` does not run these, so they can drift unnoticed.

| Suite | Compiler | Result |
| --- | --- | --- |
| PA26 | `514541f8d` | 33/33, after fixing four that also fail on `main` |
| PA42, PA43, PA44, PA45 | `0caedb7b3` | 66/66, 29/29, 29/29, 2/2 |
| PA27 | `835cdca96` | 21/45; `main` passes 14/45 |
| PA28, PA30, PA31, PA41 | none | not run |

The PA27 failures are older than this branch, which fixes seven and breaks
none. Of the 24 left, 11 are valid programs that RustGM rejects, most with
"constant raw pointer write is derived from a shared reference". The other 13
are rejection fixtures. RustGM accepts two of those, `hosted-cyclic-transitive-invalid`
and `hosted-cyclic-transitive-peer-invalid`, and rustc accepts them as well, so
their manifests need correcting. The other 11 are rejected with a different
message than expected. Results: `budgets/census-pa27-*.txt`. The census script
gives up on a batch after ten failures, so grade what it leaves out one
manifest at a time.

### Scaling

- The trait search is exponential on `budgets/h1_*.rs`.
- The ownership checker in `flow.rs` uses a dense table of up to 4M cells, and
  the destruction planner matches moves quadratically for enums with many
  droppable variants. No real crate has hit either.
- Every `rustgm` unit re-analyses the hosted std graph, about ten seconds.

## Working procedures

- **Integrating a commit:** cherry-pick onto `real-crate-fixes`, compare the
  changed lines with the source commit, then run
  `scripts/assignment_metadata.py` and `scripts/rust_audit.py`. For a conflict
  in a test manifest, run `tools/jsonmerge.py REV~1 REV path`; its arguments
  are revisions. A merged manifest matches no reference receipt, so regenerate
  one case per changed suite with `course.py paN --bless --case PATH`, adding
  `--unit` where a unit owns the case, until `scripts/check_layout.py` passes.
- **Checks against a moving branch:** run them in
  `/home/vishvananda/rustgm-integrate`, detached at the commit under test.
  `tools/batch-check.sh` is the last batch's script: fastcheck, a pinned
  build, the consumers, course suites, then the project replay.
- **Storage:** the wrapper admits a job only with 100 GiB plus its cap free.
  A cap counts everything already under that checkout's `obj/`. Use at most 8
  in the integration worktree and 12 in the main checkout.
- **`make integration-check` refuses to start** while any process runs a
  compiler from the same checkout. Keep a replay's pinned compiler in the
  checkout where the replay runs.
- **Before pushing:** rebase onto `origin/main`, then
  `make integration-check` must exit zero on that tree. It runs the harness
  and course text suites. It does not run the hosted manifests, the consumers,
  PA46 or the project builds.
- **Standing rules beyond `AGENTS.md`:**
  - Commits carry no trailers.
  - `rm` takes only literal, inspected paths.
  - Every bug found gets an audited fixture in its earliest owning assignment.
  - References are never blessed to hide a failure; rustc confirms a declared
    outcome first.
  - The project checkouts are inputs. oracle-grammar holds someone's
    uncommitted work.

`obj/handoff-20261219/backlog.md` has the history of each item.

## Worktrees

- **No agent is running.** Their worktrees are removed and their branches kept.
- **`.claude/worktrees/agent-ac5e60cada38407ee`** is kept for PA46
  qualification.
- **`/home/vishvananda/rustgm-integrate`** is the detached checking tree. Its
  `obj/candidate/` holds two pinned compilers for the soundness work: `main`
  (`8119c23d1`) and `b18` (`835cdca96`).

These older trees predate this work and were not touched. Inspect them, and
ask before deleting any.

| Worktree | Not on `main` |
| --- | --- |
| `~/rustgm-clobbers` | nothing |
| `~/rustgm-pa42-gaps` (`feat/cppgm-pa42-gaps`) | 2 commits |
| `~/rustgm-pa42-process` | 1 commit |
| `~/rustgm-pa42-target` | 22 uncommitted files |
| `obj/qualification/worktrees/pa27-dynamic-cell` | 19 uncommitted files |
| `obj/qualification/worktrees/pa28-float-extrema` | 6 uncommitted files |
| `obj/qualification/worktrees/pa31-explicit-const-drop` | 15 uncommitted files |
| `/mnt/vizier/rustgm-scratch/rustgm-backend-work` | 2 commits, 11 uncommitted files |
| `/mnt/vizier/rustgm-scratch/rustgm-pa26-work` | 2 commits, 11 uncommitted files |
| `/mnt/vizier/rustgm-scratch/rustgm-core-alias-work` | 22 commits |
| `/mnt/vizier/rustgm-scratch/pa42-*` (four) | 21 to 41 uncommitted files each |
| `/mnt/vizier/rustgm-scratch/rustgm-async-work`, `rustgm-pa29-work` | nothing |

</details>
