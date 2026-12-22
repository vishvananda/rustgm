# PA25 fixture ownership

The 530 cases belong to three released units. The
[constant evaluator](units/const-machine.json) owns 145 cases,
[constant memory](units/const-memory.json) owns 86 and
[constant calls](units/const-callables.json) owns 299. The
[original release record](../../docs/pa25-const-machine-release.md)
describes the first evaluator cases.

The [parameter patterns](spec/const-machine/native/parameter-patterns.rs)
combine a tuple struct, a tuple and a wildcard. As the two recursive
calls return they add the saved 5 and 2 to 13. A second function
borrows a field from its own parameter. Compare both constant results
with the calls made at runtime.
The [generic transfer](spec/const-machine/destruction/pattern-transfer.rs)
and [copy](spec/const-machine/destruction/pattern-copy.rs) cases use
the same `u8` argument. Only the latter has the bound needed to
destructure `Envelope<T>` for every permitted `T`.

PA25 is closed at its finite contract: `manifest.json` is exactly the union of
the released unit manifests, written by
`python3 scripts/finite_contracts.py compose pa25` and never by hand. It has no
reference receipt of its own; the released units own every sidecar.

`migrated-outcomes.json` declares accepted outcomes for the unchanged former
PA12 discriminant-statements/constant-function and PA19 generic-constant-statements
boundaries. All independently compile with pinned rustc. Their original paths and source
hashes are retained in the draft declarations; their obsolete rejection oracles
are removed from the earlier assignments. Native qualification executes both compilers before these fixtures can enter
the released PA25 manifest.

The `initializer-call-borrows/borrowed-drop*.rs` cases distinguish
constructing a variant without a destructor from constructing one with
a live drop field, calling an opaque producer or giving the enum its
own destructor. The accepted cases check the borrowed value at runtime.
The adjacent `match-drop-*.rs` cases apply the same distinctions to
matching a temporary by value, including a named constant.

The unchanged former PA9 `constant-call` boundary is also retained, with a
declared rejection: required constants cannot call non-const functions, including
when unused. Its type inspection mode preserves the original input contract.

Required families: const restrictions; pointers; recursive calls; limits; const generics.

Put required regressions here, in the earliest assignment owning all their
features. Keep draft inputs in explicit outcome files until release; then register
every input in `manifest.json`. No undiscovered fixtures may enter the graded suite.

The [const adapter packet](spec/const-adapters/README.md) declares six required
ordinary positives and four rejections before correction. All ten agree with
independent Rust object checks; all six positives execute. Valid conditional
adapters remain required while bootstrap setup and their defining-debt proof are
unfinished. Actual source-role counterparts belong to PA31; this packet does
not activate the planned assignment or generate course text oracles.

`inspection-outcomes.json` declares the entry-free library, compressed-repeat,
unused-invalid-initializer and unused-invalid-body inspection controls. The exact
proposed row grammar and ordering are in
[the constants view draft](../../docs/pa25-constants-view.md). Emit and count modes
consume the same complete checked pipeline and graph inventory. These draft
fixtures have no generated oracles and do not activate PA25.

`inline-owner-outcomes.json` registers the two unchanged scalar const/static
owner controls migrated from PA28. The current full draft inventory and its
remaining coverage questions are in [PA25 readiness](../../docs/pa25-readiness.md).

`spec/const-closures/contract.json` records four pinned independent metadata
observations for the newly exposed original-core const closure. Const creation
and a const-fn-produced runtime callable accept; missing feature/context cases
reject. The original runtime-outside-const acceptance prediction was wrong and
is preserved with its source and diagnostic. The grammar/keyword gate checkpoint
has focused local qualification. These remain planned PA25 cases: actual const
creation, callable and CTFE semantics are still required.
