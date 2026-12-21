# RustGM Programming Assignment 43 — Async lowering

The [graded suite](tests/manifest.json) contains 22 course cases. Run
`make -C pa43 test` from the repository root. This includes the hosted
async checks over the original standard library. Run `make -C pa43 test-text`
or `make -C pa43 test-hosted` to isolate either part.

Use [PA31](../pa31/README.md)'s actual source callable and coroutine
declarations to lower async functions, async blocks, and generated
coroutines. Use the ordinary typed body, ownership, and trait machinery
from earlier assignments.

## Required implementation

Build a state machine with a stable identity for each generated body.
Determine which values must survive a suspension. Preserve required
locals and their initialization state across suspension and resumption.
Use the selected future and poll contracts for readiness, pending state,
and completion.

Exercise the state after `Ready` with one additional poll in a separate
process. A poll after completion may panic, but safe code must remain
memory-safe. Track body effects and destruction so a repeated move or drop
is visible. For ordinary loans, check where each borrow ends relative to
the next suspension. A borrow used up before `Pending` needs no saved
reference. [PA44](../pa44/README.md) covers loans that remain live across
suspension and the destruction of values still owned by a cancelled future.

In the [job loop](tests/spec/hosted-pending-drop/main.rs), each poll
result can own a ticket with a destructor. With unwinding enabled,
cleanup can split the pending path into several blocks. Associate the
resume state with the actual suspension. The next poll must retry the
same child before starting another job. Verify one drop per completed
ticket in both panic strategies.

When stopping the loop at the second `Pending`, account for which tickets
have actually been constructed. The first has already been dropped and the
second does not exist yet. This trace alone cannot show that cancelling
a future releases a live ticket.

Compiler-generated coroutines preserve their resume input, yielded item,
and returned value, with the actual `Coroutine` associated items and
`CoroutineState` variants. Preserve the authored body of a `gen` block.
Its `Iterator` and `FusedIterator` behavior must follow the selected
implementation and exhaustion state. Ordinary manual implementations
retain their own typed bodies and call semantics.

Keep generated state, source declarations, and manual implementations
distinct. Transfer checked generated bodies through validated metadata
when a consumer is in another crate. [PA44](../pa44/README.md) adds loans
across suspension, pinning, cancellation, and destruction.

## Tool surface

Use the existing LowIR and crate-build interfaces. Retain the source body,
state transitions, and checked operations through lowering. Run the
generated state machine with the pinned backend.

In the student export the four executable cases in `test-text` grade the
observed behavior of your LowIR. The reference listing helps diagnose
differences. The verifier allows different function numbering, shared
specializations and frame layouts. Check the manifest's exact runtime output
and termination as well as the compiler's diagnostics and exit status.

## Check your implementation

Exercise pending and ready polls, stored locals, repeated suspension,
and resumption after a yield. Test manual resume effects separately
from generated transitions. Observe exact yielded and returned values,
and check exhaustion on later iterator calls.

The [native async cases](tests/units/async.json) check two capture-free
blocks in one body. One suspends twice and the other completes on its first
poll. Both defer their body effects through construction. A separate
`async move` case checks two owned scalar captures, including a value used
after the enclosing binding has changed and the future has suspended twice.
The [hosted async fixture](tests/hosted-async.json) checks captured values
across two suspensions over original std. Its generic functions return and
await owned async blocks with type and const parameters. The native checks
poll the `u8` and `u32` captures twice before reading both copies and each
const-specialized result.
The [async field capture fixture](tests/hosted-async-field-captures.json)
checks owned scalar fields and owned aggregate fields on both a pending
and an immediately ready path.
The scalar captures survive writes to the original fields, and the caller
can move a non-`Copy` sibling independently.
The [operand order fixture](tests/hosted-async-arguments.json) changes memory
between polls and checks the values captured before and after an await in
call arguments, tuples, arrays, struct literals, and range bounds.
The [static place fixture](tests/hosted-async-static-places.json) reads
different fields of the same static array before and after an await. It
checks both pending and immediately ready polls without copying the static
array into the frame, and a separate future reads a static scalar without
suspending.
The [partial-storage fixture](tests/hosted-async-partial-storage.json)
moves one field from a local before awaiting a child. It checks the
remaining field on either continuation, and separately restores the
vacant field before moving the whole value. A branch can also leave the
field initialized on some inputs and move it on others before the same
await. Both paths can write the field after resumption.
A nested product can be absent on one branch and partly initialized on
another. Resuming preserves the initialized sibling and allows the source
to replace the nested product on both paths.
The [stack borrow fixture](tests/hosted-async-stack-borrows.json) checks
shared and mutable borrows of locals whose storage ends before suspension
or begins after resumption. It does not store borrowed addresses in the frame.
The [async stack cleanup fixture](tests/hosted-async-stack-cleanup.json) checks
that stack-only locals and temporaries run their destructors before either await
and on completion. It checks the trace at each pending poll and at `Ready`.
The [owned async output fixture](tests/hosted-async-owned-output.json)
checks that early and normal returns transfer the active `Ready` payload to
the caller before local cleanup, including a future with no suspension.
The [owned child fixture](tests/hosted-async-owned-child.json) moves the
active child payload out of `Ready` before continuing. Both the local
consumer and the caller observe one destructor per payload. The
[unwind fixture](tests/hosted-async-stack-unwind.json) checks that a destructor
after resumption can unwind through an outer stack cleanup without rerunning
either destructor.
The [interrupted return fixture](tests/hosted-interrupted-returns.json) checks
both early and tail returns after suspension. An unwinding destructor stops
delivery to the caller, while a normal edge delivers the original owned value.

The [branch and loop fixture](tests/hosted-async-branches.json) resumes from
either branch and revisits a single await in a loop. A match reads its
scrutinee from a temporary created only after the child returns Ready.

The [residual fixture](tests/hosted-async-residual.json) awaits an original
`poll_fn` future before taking the success or error edge of `?`. The error
calls its actual `From` conversion and skips the rest of the continuation.
Both edges drop the stack-only local once before handing the result to the
caller.

In a [resumed formatting call](tests/hosted-async-format.json), the
compiler generates the poll method, but the function that contains the
async expression determines the types and lifetimes used by the call.
Keep that relationship when selecting a generic callee for the resumed
body. Two instances of one async function can use different callees.
The [original pin macro fixture](tests/hosted-pin-macro.json) polls a future
through the actual `std::pin!` expansion. The pinned value remains in scope
after the macro's labelled block and survives both polls. The caller does
not request the internal feature used by the macro.

The [saved operand fixture](tests/hosted-operand-storage.json) also uses
non-`Copy` aggregates and an indirect callee. The generated frames keep the
exact values evaluated before an await or yield. The iterator computes the
assignment destination after the right operand, and can move between
resumptions. The compiler preserves the checked source move when the slot
is stored in the generated frame. This does not permit moving non-`Copy`
values from ordinary borrowed storage.

The draft coroutine cases check the `#[coroutine]` marker's placement, input,
duplicate rule, and feature requests. The
[hosted generated coroutine](tests/hosted-generated-coroutine.json) resumes a
static coroutine through the actual `Coroutine` and `Pin` declarations.
It checks the initial parameter, new inputs at successive yields, the saved
initial parameter across suspension, and a return type distinct from the
yield type. It also observes dormant construction and the number of effects.
A separate coroutine changes an input between three yields and checks that
previously evaluated call, binary, and tuple operands retain their values. A
`gen` block checks call operands on both sides of a yield and fused exhaustion.
The [owned coroutine captures](tests/hosted-coroutine-field-captures.json)
case separates fields captured at construction from the initial and later
resume inputs. It also checks that an uncaptured sibling can move independently.
The generator type checks require a common item type for every `yield` and
check that resuming a `gen` block supplies `()` to the yield expression.
For capture-free blocks with a determined item type, the compiler binds that
type to the actual `Iterator::Item` declaration. An original std client can
require the item equality together with `FusedIterator` during type checking.
The authored control-flow body holds the `yield` operations and their typed
items. The [native construction case](tests/spec/generator-construction/native.rs)
checks a capture-free block whose scalar binding stays live across a yield.
The C observer confirms that constructing the frame leaves the body dormant.
The [native resume case](tests/spec/generator-resume/native.rs) drives the
generated iterator through two yields and checks that it stays exhausted. Its
second yield uses the scalar saved by the first suspension. It also checks a
yield in each branch, a shared continuation, and repeated yields from a loop.
An owned `gen move` case observes both scalar captures after the enclosing
variables change. The [hosted generator fixture](tests/hosted-generator-captures.json)
also exercises original std with an owned capture, dormant construction,
and repeated exhaustion. The [stack cleanup fixture](tests/hosted-generator-stack-cleanup.json)
checks that nested locals and discarded owned temporaries run their destructors
in lexical order before suspension and at completion, including when the
iterator moves between resumes. The [owned item fixture](tests/hosted-generator-owned-items.json)
checks that only the iterator's caller drops yielded items. The
[owned coroutine return fixture](tests/hosted-coroutine-owned-return.json)
checks both early and tail returns without unwinding. Borrowed captures and cleanup of values live across suspension remain open.

The [aggregate storage fixture](tests/hosted-generator-storage.json) reads
and changes a nested field across successive yields. The
[field capture fixture](tests/hosted-generator-field-captures.json) captures
two fields by value and checks that their original values survive later
writes. The caller also moves a non-`Copy` sibling out of the original
aggregate after creating the generator.

The wide-state fixture uses original std and checks 256 distinct await sites
in one function. It expects 256 pending polls followed by the returned value.
Run `scripts/check_hosted_fixture.py` with the optimized compiler and the
[wide-state manifest](tests/hosted-wide-state.json).

The [separate crate fixture](tests/spec/source-generated-transport/outcomes.json)
polls two generic future instances from a separately compiled provider
with the pinned Rust oracle. The v14 export check reaches the authored
future ownership boundary and verifies that the compiler emits no packet.
The v16 client reads the separately emitted packet and polls `u32` and `u8`
instances. A C observer checks the exact returned values at both widths.
The fresh client also polls a provider future that moves one field before
suspending and returns the remaining field after resumption.
The same fixture checks a separate consumer polling through one or two
suspensions. The two-suspension cases keep `u8` and `u32` locals and an earlier
await result live until the final poll. The artifact validator checks the
position of each poll evaluation before sealing the provider body.
The client also polls two authored async blocks inside a separately compiled
function, including an owned scalar capture and a block that completes on its
first poll. A generic function returns an owned async block through `impl
Future`. Fresh consumers instantiate it with `u8` and `u32` captures and two
different const values. They verify the pending poll, the two copies of the
captured value, and the const-specialized result.
The v16 fixture also passes an authored `gen move` iterator and a static
coroutine to fresh consumers. The iterator keeps a captured value across a
yield and stays exhausted. The coroutine keeps its capture, receives a new
input at each resume, and returns a value of a different type from its yields.
The consumers construct the frames from the checked bodies in the packet.
A separate owned-item client observes the provider’s lexical cleanup before
the first yield, then drops the transferred item in the consumer. Exhaustion
runs the final local destructor exactly once.
A second client polls an imported future with an owned Boolean argument.
It observes the early and tail `Ready` values and the destructor order on
both sides of the crate boundary.
The [generic hosted fixture](tests/hosted-generic-resumables.json) also
checks `gen move` and static coroutine bodies with enclosing type and const
parameters over original std. Fresh v16 consumers replay both forms with
their inherited `Copy` premises and independently selected const arguments.

The [nested owned capture fixture](tests/hosted-nested-resumables.json)
polls an outer async block through two distinct suspensions, including an
inner future that captures an enclosing field, a scalar, and a local. It
also calls a nested generator through the actual `Iterator::next`, matches
the temporary result, and checks outer exhaustion. Both cases can move an
uncaptured sibling independently. The compiler consumes the child's sealed
capture paths and frame before emission, and executes stack-only temporary
materialization in authored order. A [separately compiled provider](tests/spec/source-generated-transport/nested-iterator.rs)
retains a nested iterator's type and const arguments, call, pattern
temporary, evaluated aggregate and fused exhaustion through v16. General
borrowed captures, computed addresses across yield, and cleanup-bearing
nested frames remain open.
