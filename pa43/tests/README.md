# PA43 fixture ownership

The [graded manifest](manifest.json) and its [async component](units/async.json)
check scalar results from async functions with and without scalar captures. The authored bodies
are shared by both compilers. Pinned Rust uses the original standard library
poll contract, and RustGM checks the fixture's source role declarations. The
same C observer reads `u8`, `u32`, `bool`, `f64` and `u128` results.
The integer cases exercise narrowing conversions. The floating-point case
combines a widening conversion with addition inside the generated poll.
The observer passes different integer and floating-point captures and drops
a separate unpolled future.
The observer also constructs and drops a future whose body contains `.await`.
It records the calls before construction and after drop, with no conversion
event between them.
Two generated futures each poll a child that returns `Pending` twice. The
observer checks one conversion per future, the ready value and a scalar local
restored after suspension. A separate future is dropped after its first pending
poll.
A two-await future starts the second child in the same poll that completes
the first. The observer checks both conversions, the pending and ready
results, and a scalar local restored after both suspensions.
The provider declares the two source panic hooks. The observer repolls a
completed future in a child process and verifies that it aborts.
A separate future chooses its child in an `if` before awaiting it. The
observer checks that each arm reaches the expected result after pending polls.
A second future restores a Boolean after its await and uses it to choose the
return value. The observer exercises both outcomes.
A third restores the condition after the first await and uses it to choose
the input to the second child. The observer checks both conversions and both
possible ready results.
Another future awaits in either branch and executes a shared continuation.
The observer checks that only the chosen child converts and polls. Both arms
restore a shared capture, and one also restores a branch-local value.
A separate future moves a two-field non-`Copy` struct through suspension.
The observer reads both fields and the child's result after resumption.
An additional case moves the same type into the constructor and restores
both captured fields after suspension.
A future with no await returns a two-field result on its first poll. The
observer checks both branches of its authored body. A generic no-await
future returns its captured value and const parameter on the first poll. The
observer checks two concrete types and drops a third instance before polling.
Two specializations of a const-generic body restore the same physical frame
layout after pending polls and use their distinct const values on resume.

The unwind-profile case links the same C++ observer with each compiler.
It checks normal completion, an exception during conversion, and a distinct
exception on the child's first resumed poll. Both exceptions reach the outer
handler with their original payload.

The [formatting fixture](hosted-async-format.json) resumes two instances
of a generic function and an async block. It prints their saved values
using the original formatting macros and checks the sequence of polls.

The same job loop runs with [unwinding](hosted-pending-drop-unwind.json)
and [abort](hosted-pending-drop-abort.json). Each child suspends once
before returning a ticket. The drop log must read `1` after cancellation
during the second job and `1234` after a complete run.

The [hosted async fixture](hosted-async.json) builds original std with RustGM.
It uses the source `Future`, `IntoFuture`, `Pin`, `Context`, and `Waker`
declarations. The child suspends twice and the final poll returns its result
and the two fields of an owned capture. The fixture checks both branches of
an immediate aggregate result and calls the original `Coroutine::resume`
trait on a manual implementation that yields once and returns on its second
resume. It also checks the two concrete generic futures and the results of both
const-specialized futures after two pending polls. Run the comparison with
`make test-hosted-pa43`.

The await fixture keeps a local for use after the awaited value is ready.
The deferred-body test checks the selected `IntoFuture` call, the typed
suspension operand and the result binding through ordinary ownership and
loan verification. The checked await records the converted future and the
local read after resumption. The layout test checks the slots assigned to
both values after template verification.

The [generator resume case](spec/generator-resume/native.rs) compares the
generated `Iterator::next` with pinned Rust. The C observer sees zero effects at
construction, one effect per resume, the restored scalar, and two consecutive
exhausted results. The same observer checks both branch arms, a shared
continuation, and repeated yields at the same site in a loop. An owned `gen move`
case retains a `u8` and a `u32` across suspension after their enclosing bindings
have been reassigned.
The [hosted generator fixture](hosted-generator-captures.json) drives an owned
generator through the original std iterator and atomic APIs. It checks both
yielded values, the effect count, and two consecutive exhausted results.
The [generated coroutine fixture](hosted-generated-coroutine.json) exercises
`Coroutine::resume` on a compiler-generated body. The initial parameter
stays live across two yields, each later call supplies a new input, and the
coroutine returns a distinct type through `CoroutineState::Complete`.
`make test-hosted-pa43` also runs the hosted aggregate storage and projected
field capture comparisons for generators and coroutine closures.

The full contract includes poll transitions, stored locals, readiness and
suspension state.

Follow the [owning brief](../README.md) and
[library bootstrap plan](../../docs/library-bootstrap-roadmap.md).
Declare independent outcomes before creating text references. Register every
input in a nonempty `manifest.json` when the stage is ready for activation;
no undiscovered fixtures or empty-suite success. Preserve upstream checksums,
configuration/build provenance and linked native output evidence.
