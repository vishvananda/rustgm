# RustGM Programming Assignment 17 — Destruction

Extend [PA16](../pa16/README.md) to check and lower implicit destruction.
Use Rust 1.98.0, edition 2024, on Linux x86-64 with aborting panics.

## Required implementation

Extend checked Rust-to-LowIR lowering with implicit destruction. An initialized
value is destroyed when its drop scope ends or before an assignment overwrites
it. Moves transfer ownership without destroying the source. A partial move
leaves cleanup only for initialized remaining fields. A value that was never
initialized must not be destroyed. Check every typed body, including unused
functions, before allowing execution.

Recognize the language `Drop` trait by its resolved identity, including prelude,
qualified, imported, reexported and macro-generated paths. A user trait merely
named `Drop` is a different trait. Support implementations for concrete local
structs and enums, including lifetime parameters, aliases and explicit lifetime
bounds already supported by PA15. Require exactly the applicable `drop` method,
a mutable reference receiver, unit result and the Rust calling convention.
Validate receiver lifetimes, implied bounds, duplicate implementations and the
incompatibility of `Copy` with custom destruction. An implementation cannot
specialize lifetimes or require stronger bounds than its target type.
Direct calls to or extraction of the destructor method are rejected. General
trait/inherent methods and type/const-generic instances remain PA18–PA20 work.

A custom destructor runs before automatic destruction of its fields. Struct
fields and tuple fields are destroyed in declaration order; enum cleanup uses
only the active variant's fields. Array elements are destroyed in increasing
index order, including zero-sized elements. A reference does not own or destroy
its referent. A zero-length array owns no elements, but an evaluated nonconstant
repeat operand still has its own cleanup obligation. An enclosing custom
`Drop` implementation forbids moving non-Copy fields out of that object;
whole-object moves, Copy reads, borrows and valid field replacement remain valid.
Enums implementing `Drop` cannot be cast to integers, even when fieldless.

Constant expressions must not destroy owned temporaries, including through
projection, update or an ordinary zero-length repeat. Check unexecuted branches
and preserve the pinned stable compiler's restriction on partially moved
constant temporaries. A constant can transfer a Drop value to its result.
Immutable static reads and references with static lifetime extension remain
valid; static extension is distinct from promotion. These rules apply to the
existing constant-expression subset, without enabling general const functions.

## Scopes, evaluation and loans

Follow the pinned Reference's [destruction rules](../doc/rust-reference/src/destructors.md).
Block locals drop in reverse declaration order, including declarations initialized
later. Bindings within a pattern use their declaration order; or-patterns take
that order from the first written alternative. Parameter bindings and remaining
parameter fields keep their specified ordering. Nested scopes exit from inside
out on normal completion, return, break and continue. Values transferred by a
return or break remain owned by their destination.

Retain temporary creation scopes and edition-2024 lifetime extension through
borrow, aggregate, constructor and block expressions. An ordinary call does not
acquire constructor-style lifetime extension. Do not promote values that need
destruction to permanent storage. Expression statements, unused temporaries,
partially consumed aggregates, match scrutinees, let-else failures, condition
chains and failed or retried guards must all use their actual cleanup scopes.

Drop a `super let` binding at its checked outer temporary boundary, rather
than the inner lexical block's exit. An extending labelled block can keep the
value through the enclosing binding's scope. An ordinary call does not
extend its argument temporaries beyond their usual temporary scope.
Temporary lifetime extension and cleanup ordering must agree: extending backing
storage while destroying its value early is incorrect.

A [borrowed array](tests/spec/temporaries/borrowed-arrays/drop-after-call.rs)
can contain values with destructors that read or change their referents.
For a parameter of type `&'a [Member<'a>]`, a call can finish using the
array before the end of the statement. Keep the references inside each
member live until its destructor runs. Reject a returned reference that
would still borrow the temporary array after that point.

Assignment evaluates its incoming value, destroys the initialized old destination
and then stores the replacement. Preserve projection evaluation and one-time
side effects. Reinitialization, conditional initialization and partial moves
require path-sensitive cleanup; loops must refresh the appropriate state.
Real successor edges can carry cleanup. Imaginary pattern proof edges must not
execute cleanup or become runtime branches.

Run initialization, storage, region and loan checking against the ordered cleanup
plan. Destructor uses can keep a loan live beyond the last ordinary read. Keep
ordinary use requirements distinct from destructor requirements. Whole moves
and defining replacement stores end the old owning value's obligation; partial
field moves preserve the containing value's lifetime requirements. Permit access
after a completed replacement only when no other live holder retains the old
loan. Reject early referent access, references to expired storage, incompatible
reborrows and invalid destructor field moves. An empty destructor body still
imposes its declared lifetime requirements.

A [conditional move](tests/spec/loans/conditional-owner/taken.rs) ends
the original owner's cleanup obligation on the path that moves it.
If a function consumes the owner and drops it before returning, that
branch can use the referent again. The other branch still needs the loan
until cleanup. Moving the owner into a second local keeps the loan live
until that local is destroyed.
A [mutable reference to a slot](tests/spec/loans/conditional-owner/cursor.rs)
holding a copy of the borrow can expire before the write. Reject the
write when the [copy is read afterward](tests/spec/loans/conditional-owner/alias.rs).

## LowIR contract

Use PA11's `rustgm --emit-lowir` interface and input/output options. Emit
LowIR after the destruction proof succeeds. A source error exits 1 with a
diagnostic and empty standard output. Implement the proof and lowering in
your Rust frontend.

In a [conditional initialization](tests/spec/counters/conditional.rs),
omit a redundant drop flag clear when another write to the same flag
follows in the same block. Storage-live events, other flag writes and
a store of an already evaluated value into a plain local can intervene.
Keep the clear across an operation that can observe it or unwind. Check
both paths by counting destructor calls.

Consume typed statement, cleanup and flag events; never reparse rendered proof
text. Shared destructor glue is emitted on demand as `rg.drop.N`, with one
pointer parameter and no result. `N` identifies the selected recipe in deterministic
construction order. Custom destructor bodies use the ordinary `rg.N` function
identity and receiver ABI. Block, slot, temporary, signature and global numbering
follow the existing deterministic LowIR writer. The checked program retains the
selected plans; an unproved candidate list cannot authorize lowering.

Flags start false and change at the selected initialization/consumption events.
Guard a whole contiguous array interval outside its counted element loop when
one condition covers the interval. Tag checks guard variant-specific field
cleanup. Reuse layout facts and field identities. Give zero-sized receivers
stable aligned backing. Implicit cleanup of a packed field copies it into aligned
storage before calling its glue; an ordinary unaligned source borrow stays invalid.

Earlier type and body inspection modes may expose pending destructor facts.
The PA14–PA16 ownership, region and loan inspection modes retain their explicit
pending-destruction boundary; they do not inspect the completed PA17 execution
plan. PA17's checked LowIR path provides that combined proof. Panic remains abort:
there is no unwinding cleanup, landing pad or exception ABI until PA40. Standard
library destruction helpers, custom smart pointers, closures, unsized owned
values and async cleanup retain their later assignment owners.

## Efficiency

Parse once and consume retained typed facts. Use compact IDs, flat arenas,
sparse move paths/flags and iterative worklists. Share nominal recipes across
lifetime instantiations; do not confuse a layout representative with lifetime
arguments needed by the loan proof. Never enumerate array lengths during
analysis or emit one instruction sequence per element. Preserve zero-sized
runtime call counts even though their byte stride is zero.

Cap recipe query work at 1,000,000 steps, selected planning and
cleanup emission at 32,000,000 work units, and selected plan/recipe storage at
64 MB under their respective accounting. The ordered timeline caps at 4,000,000
points; PA16's storage/loan limits still apply. Release per-body proof scratch
promptly. Bodies with no runtime cleanup retain no execution event tape.
A block's join state covers the owned values it can hold, not every owned
local of its body, so a match whose hundreds of arms each bind and move owned
values plans within that cap.
When several returns see the same initialized fields of a local, they can
share a cleanup plan. Each return still runs its own cleanup. After another
field moves, only the fields that remain initialized may drop there
([shared cleanups](tests/spec/field-moves/shared-cleanups/)).
A moved field can retain a nonzero offset in that plan. Count only the
address calculation for such a step if it has no flag or destructor
([moved offsets](tests/spec/field-moves/shared-cleanups/moved-offsets.rs)).
The [same enum](tests/spec/field-moves/shared-cleanups/variant-plans.rs)
can occur at several cleanup sites. Sites can share actions when their
field offsets, recipes, flags and branch destinations agree. Each site
uses its own value and tests its own discriminant before dropping fields.
After [inspecting an enum](tests/spec/field-moves/shared-cleanups/borrowed-variant-plans.rs)
through a shared reference, each arm can still use the variant it matched.
Keep tracking the discriminant if the path crosses interior mutability or
a mutable or raw borrow could replace the variant. Drop the fields of
the variant present at scope exit exactly once.
A body with many conditional drops and another with many distinct partial
drops must also fit when checked in sequence. Reuse buffers where possible
and reclaim unused capacity when those bodies peak in different tables
([successive bodies](tests/spec/field-moves/shared-cleanups/successive-bodies.rs)).

## Run the tests

Run the PA17 test target from the repository root.

```sh
make -C pa17 test
```

[The manifest](tests/manifest.json) covers destructor identity and headers,
field moves, loans, replacement, temporary scope, constant expressions,
and cleanup order. The `order/` fixtures use a no-op `trace(u8)` function so
you can inspect the LowIR call order. For additional executable checks,
write a destructor that records a counter or an ordered sequence and use
the [PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable).
