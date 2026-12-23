# RustGM Programming Assignment 16 — Borrow checking

Build on [PA15](../pa15/README.md) to prove that borrows remain live only
while their storage is available and that loan accesses are compatible.
Use Rust 1.98.0, edition 2024, on Linux x86-64.

## Required implementation

Combine the PA15 lifetime contracts with definite storage availability, PA14
moves/initialization, non-lexical use liveness and loan conflicts. Preserve
source place identity before erasing references into LowIR. Check every typed
body, including functions that executable reachability later omits. Imaginary
pattern successors remain proof edges.

Infer reference-use regions over CFG points. Last use can end a loan before its
lexical scope ends; a reference that survives a branch or loop must remain
valid on every relevant path. A loan reaches an access through a joined
pointer only on its own branch: after
`let (n, s) = if f { (1, &mut *s) } else { (0, s) }` the new `*s` is either
the reborrow or the original referent, so it does not conflict with the
reborrow's loan, including through a tuple or struct field
(`tests/spec/loans/branch-joined-pointer.rs`). Reborrow relationships retain
their directed ancestry. Accessing a mutable borrow's referent differs from
overwriting the pointer variable that contains it. The overwrite releases loans
taken through the old pointer, but not a loan taken through another named
reference, even when the new pointer was reborrowed from it. Check temporary,
local and promoted storage ends, including edge-specific ends and diverging
control flow.

The [selected reference](tests/spec/loans/selected-borrows/basic.rs)
can be borrowed again and used after another test. Retain the choice
through that test, even when the paths [rejoin](tests/spec/loans/selected-borrows/rejoin.rs)
before the use. Check whether a conflicting loan could have been issued
in the meantime, including on a [loop path](tests/spec/loans/selected-borrows/loop-write-reject.rs).

A repeated call or borrow defines a fresh result value on each loop visit.
Retire loans through the replaced temporary while preserving loans on real
input places; check a shallow write before replacing borrowed temporary
storage. A reference in a call result reborrows each argument reference whose
lifetime the callee's signature gives it, including references held in fields
of the result and of by-value arguments. Overwriting a local ends the loans
reached through a reference it held. In the loop
`cur = match &mut cur.next { Link::More(next) => &mut **next, .. }`, each visit
binds `next` again, so its `**next` does not conflict with the previous visit's
reborrow of the old `**next`.

A [loop pattern](tests/spec/loans/row-loans/view.rs) can bind a new
mutable reference on each visit and pass it through another call.
Track the value used by the reborrow, including through a temporary
or a two-phase borrow. A [second call](tests/spec/loans/row-loans/again-reject.rs)
using the same value conflicts if the first result is still live.

A cursor can also advance through a mutable reference returned inside
an enum by a method. Follow the reaching writes from each match arm to
the call that supplied its reference. A new result can replace the old
one while a borrow of the current child still prevents a write through
its parent ([cursor methods](tests/spec/loans/cursor-method/)).
If the method returns a mutable reference to an enum, the cursor can
also advance to a [field of its variant](tests/spec/loans/cursor-result-fields/).
Track that field on each result. Access to the parent still conflicts
with a live exclusive borrow of the child.

In a loop that advances a shared slice by several different offsets,
retain the origins of the slice across branches and calls. Share searches
for the same reaching writes across these paths. A field write replaces
only that field, and a live borrow of a sibling still prevents an
overlapping write (`tests/spec/loans/reaching-writes/`).
A mutable borrow is promoted only when it borrows a whole empty-array
temporary, as `&mut []` does; `&mut ([], 1).0` borrows a field of a temporary
and is not promoted. Borrowing promoted storage writes no local storage, so a
loop may pass a fresh `&mut []` where a longer-lived reference is required on
every visit; the new reference retires loans through the previous one.

Shared loans permit shared reads and exclude conflicting writes. Mutable loans
exclude conflicting reads/writes while permitting access through their own
checked reborrow chain. Check shallow pointer/tag/metadata access separately
from deep referent access. Moves, writes, storage ends and guarded captures
participate in the same proof. Disjoint fields and selected pattern slices may
be borrowed separately; arbitrary runtime indices remain conservative. Empty
and zero-sized selections still require valid storage and permissions.

A wildcard discards the result after any coercion. For a local
`x: &mut u8`, [`let _ = x;`](tests/spec/mentions/discard-plain.rs)
only mentions the place. [`let _: &mut u8 = x;`](tests/spec/mentions/discard-uninitialized.rs)
reborrows through the pointer, so it must be initialized and available.
Check the new loan against existing loans even if the result is unused.

A shared-reference expectation can request a reborrow of the source place,
for example when a call introduces a fresh expected lifetime or a local
annotation leaves its pointee unresolved. Prove the fresh borrow's lifetime
and loan. Preserve the selection through nested groups, branches, tails,
unsizing, and type refinement. An identical determined reference type uses
ordinary value rules. With no Copy implementation, that use can move the
value. Ordinary generic value arguments and inferred bindings also use the
value rules.

Implicit mutable call-argument reborrows can reserve a loan before evaluating
later arguments and activate it at the consuming call. Explicit `&mut` borrows
are immediately exclusive. A reservation permits intervening shared reads but
not writes or a conflicting live loan at activation. Do not extend a temporary
reborrow through a block tail merely because it appeared as a call argument.

For the pinned compiler's `super let` syntax, the name remains lexical but
its storage follows the containing expression's temporary scope. The loans
end at that actual storage boundary. The compiler checks the feature request
or the defining macro's allowance at the keyword.

Match decisions protect tested places and read-only guard bindings, retry
written alternatives in order, and delay owning captures until success. Slice
patterns test length before element selection. Their typed minimum lengths and
excluded prefix/suffix counts justify disjoint captures, including nested rest
slices. String patterns compare exact bytes after a length check. These checks
must remain valid through guard retries and imaginary proof paths.

Compare borrowing a field that holds a shared reference with copying that
reference and reading through it. Identify the storage that each operation
needs to keep live. In a loop, trace a loan across the back edge and check
which iteration produced the reference used on the next pass.

In [a loop passed to a slice parameter](tests/spec/loop-results/break-unsize.rs),
each reachable `break` contributes a value to the same coercion site.
The arrays may have different lengths. Both references must remain
valid for the call.

## Reference execution

Only the combined checked program can cross into LowIR. Sized references use
thin pointers. Slice and `str` references use the course's 16-byte, eight-aligned
pointer/length representation; length counts elements or UTF-8 bytes. This is a
course ABI, not a stable Rust ABI claim. Dynamic indexing checks bounds before
address calculation. Metadata and reference coercions preserve their typed
proofs, including zero-sized elements and empty slices.

Borrowed values need stable storage, including aligned nonnull backing for
zero-sized values. Preserve snapshots when arguments, returns or assignments
copy aggregates containing references. Persistent constants and readonly statics
retain typed data identity and relocations. A NaN that constant arithmetic or a
constant width-changing float cast computes is rustc's canonical positive quiet
NaN (`0x7FC00000`, `0x7FF8000000000000`), whatever its operands carry; a copied,
reinterpreted or negated NaN keeps its bits, negation flipping only the sign.
Static addresses do not read static initializer values. Preserve direct shared
borrows of immutable statics in the loan report. Passing many such addresses
to a function that updates a local should take work proportional to the calls.
The local's own loans still exclude conflicting writes, and the static stays
read-only ([tests](tests/spec/loans/static-borrows/)).

Packed fields retain their declared offsets; taking an
unaligned reference is rejected even in an unused function or an unevaluated
constant branch. A packed constant borrow demands complete enum discriminants
before caching its referent layout, including nested and zero-length array fields;
real layout/discriminant cycles are rejected. Eligible promotions
share backing while preserving source effects and checks.

PA17 owns user destruction and destructor liveness. General trait methods,
unsized user types, const functions/mutable constant memory, unsafe accesses and
unwinding remain their later assignments. Successful borrow checking cannot
silently authorize those capabilities.

Follow a promoted `&&str` through both indirections. The inner reference
must still describe the bytes and their length. Compare the
[nested string](tests/spec/wide-native/nested-text.rs) with the
[slice control](tests/spec/wide-native/nested-slice.rs). For a shared
reborrow, try two ordinary calls using the same mutable reference. PA30
adds an external observer for call order.

A guard must preserve the facts used to select an arm. In an uncalled
function, compare a [write through an alias](tests/spec/loans/guard-alias-write.rs)
with a read and a write to an unrelated local. Track the tested place through
the guard, including mutations that could change which pattern matched.

For a `ref mut` pattern, including one inferred from a mutable reference,
start the borrow when the pattern binds. The guard sees a read-only view
of that binding. A [shared reborrow](tests/spec/guard-reborrow/success-arm.rs)
can live into the chosen arm. While it is live, reject writes through the
binding or the original place. A failed attempt ends the binding's storage,
so [a fallback arm](tests/spec/guard-reborrow/failed-arm.rs) cannot use
that reborrow. A [copied shared reference](tests/spec/guard-reborrow/saved-disjoint.rs)
still points into the original place after a failed guard. The fallback
can write the other field, but a [write to the borrowed field](tests/spec/guard-reborrow/saved-overlap-reject.rs)
conflicts with a later read through the copy.

Do not extend a pattern borrow to the end of the guard solely because the
pattern names it. In [the unused binding](tests/spec/guard-reborrow/dead-binding.rs)
the guard can take another mutable borrow of the untested field.
[Reading the binding in the arm](tests/spec/guard-reborrow/live-binding-reject.rs)
keeps the first borrow live. The guard cannot
[borrow the binding itself as mutable](tests/spec/guard-reborrow/borrow-binding-reject.rs).
In [the retry program](tests/spec/guard-reborrow/guard-retry.rs), check the
arm's shared reborrow up to its last use, then allow a write through the
original exclusive reference. The same field can be tested on a retry.

In [the swap program](tests/spec/guard-reborrow/paired-alternatives.rs),
each alternative can bind `a` and `b` to different fields. The call takes
two mutable reborrows from the same successful alternative. Keep the loan
origins together when paths join. The first field can supply either
argument, but no single path supplies it to both. The [unguarded pair](tests/spec/guard-reborrow/paired-by-tag.rs)
uses the same rule. If a [later choice](tests/spec/guard-reborrow/paired-conflict-reject.rs)
lets both arguments borrow the same field on any path, reject the call.

Reading an [enum discriminant](tests/spec/guard-reborrow/tag-read-reject.rs)
conflicts with a live exclusive borrow of a variant field. When consecutive
arms [first test the same discriminant](tests/spec/guard-reborrow/shared-decision.rs),
that decision precedes the pattern borrow and can serve the later arms too.
An [intervening wildcard arm](tests/spec/guard-reborrow/new-decision-reject.rs)
breaks the sequence. Check the next tag read against loans that reach it.

## Text contract

```text
rustgm --emit-loans [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
rustgm --emit-lowir [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Use PA11's input, configuration, and output options. After checking contracts,
storage, ownership, loan conflicts, and alignment, begin loan inspection
with `loans-crate 1`. A source failure exits 1 with empty standard output
and a diagnostic.

Bodies follow typed-program order, beginning `body N source=FILE:NODE`. Bodies
with no borrow operations have no loan records. Write the records below for other bodies.

- `  place pN root=lN|vN|static:N`, optionally ` parent=pN`, then a projection
  and ` shared=true|false`. Projection spellings are `dereference mutable=BOOL`,
  `tuple-field=N`, `nominal-field=N`, `index=N`, `range=START..END`,
  `from-end=N minimum=N`, `subslice prefix=N suffix=N` and `dynamic=vN`.
- `  loan qN borrow=vN place=pN region=gN kind=shared|mutable|two-phase`.
- `  point tN block=bN at=sN|end reachable=true|false`.
- `  live-region gN word=N bits=HHHHHHHHHHHHHHHH`.
- `  state tN word=N live=HHHHHHHHHHHHHHHH activated=HHHHHHHHHHHHHHHH`.

Places and loans retain deterministic construction order. Place IDs belong to
the canonical overlap index, not the typed-body projection arena. Local/value
roots refer to BodyIR identities; `shared` records a shared dereference in the
path. Guard-view aliases may expand one borrow value into several loans. The
region IDs refer to that body's PA15 graph.

Points enumerate each block's statements and terminator position in block order,
including unreachable blocks. `sN` is the global BodyIR statement index. A live
region word contains 64 point bits, least significant first; a loan-state word
contains 64 loan bits. Words are lowercase, zero-padded hexadecimal. Omitted
words are zero. Live-region records sort by region then word; state records
sort by point then word and are present only for reached, nonempty states.

State is recorded after pruning by use liveness and before the point's access.
At calls it includes two-phase activation; a newly generated loan first appears
at a following point if still live. `activated` marks activated two-phase loans;
immediately mutable loans are exclusive by their `kind` even with a zero
activation bit. Joins retain may-live/may-activated loans, not an execution trace.
External lifetimes cover all CFG points; the contract-only local sentinel is
never a runtime seed. Do not interpret a live-region bit alone as a generated
loan: forward loan reachability is separate.

Each body ends `end-body`. The final line is
`eof bodies=N loans=N places=N points=N region_words=N state_words=N`.
Use `--emit-lowir` for the executable cases in the manifest.

## Efficiency

Use sparse canonical place recipes, compact IDs, iterative fixed points and
bounded bitsets. Retain only observed references and projection relationships;
never enumerate an array merely to analyze a pattern range. Loan block state
caps at 4,000,000 words (64 MB) and charges 32,000,000 work units per body.
Runtime regions cap retained sparse words/pending deltas at 500,000. Optional
inspection snapshots cap at 2,000,000 nonzero words (48 MB). Executable
verification runs the same proof without allocating inspection traces.

## Run the tests

Run the PA16 test target from the repository root.

```sh
make -C pa16 test
```

[The manifest](tests/manifest.json) covers last-use liveness, reborrows,
two-phase activation, loops, disjoint fields, temporary storage, and
reference execution. For executable cases, use the
[PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable).
PA24 builds on the distinction between a call that reborrows a referent
and an unchanged reference value that still carries its original storage
provenance.
