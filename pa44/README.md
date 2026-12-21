# RustGM Programming Assignment 44 — Async ownership

The course suite checks pointer receivers. The hosted and separate-crate
suites check actual polling, retained storage and destruction.

Extend [PA43](../pa43/README.md)'s suspension state machines with borrowed
storage, pinning, cancellation, and async destruction. Reuse the ownership
and loan checks from PA14–PA17 and the applicable pointer validity rules
from PA27.

## Ownership across suspension

Prove the lifetime and place of each retained borrow. Preserve captured
storage at the required address when the future is pinned. Check reborrows,
receiver selection, `Unpin` requirements, and projection legality. Keep
storage and cleanup obligations valid at each suspension, resumption, and
exit. Include self-referential state, async closures, and async trait
methods. An async closure's body result is not its call's returned future.
For a lending call, retain the receiver borrow until the returned future is
finished or dropped. A consuming call owns its captured environment instead.

An [async block](tests/spec/hosted-block-poll/main.rs) can borrow a local
through several polls, mutate one field while the caller uses a sibling,
or take ownership of a value that it consumes. Choose the capture for each
place and carry every borrowed lifetime in the future. Reject conflicting
access while the future can still use a borrow. Dropping a pending future
releases the borrow and leaves the caller's value in its last written state.

## Cancellation and destruction

Pair the [PA43 loop](../pa43/tests/spec/hosted-pending-drop/main.rs)
with a future that owns a guard across `Pending`. Record the trace before
dropping the future and again afterward. Only the second example has
a live guard to destroy on cancellation. Compare with unwinding from a
poll after resumption and check that each guard is dropped once.

Use the actual source `AsyncDrop` declarations and checked Pin receiver.
Implement the compiler-generated operation for `async_drop_in_place`.
Retain its suspension and cleanup behavior, including recursive cleanup
of owned fields. Source placeholders and declaration metadata alone
supply no generated state machine. Polling the helper is what runs async
cleanup. Dropping the helper does not poll it or run the rest of its async
destruction. If an async destructor unwinds, run the ordinary synchronous
cleanup for the remaining fields in declaration order. Do not repeat a
completed field or re-enter the failed destructor through its sync counterpart.

Destroy only the initialized values owned by the suspended or completed
state. Preserve source cleanup order and the exclusion between Copy and
destruction. Use [PA29](../pa29/README.md)'s typed artifact boundary for
imported operations and the source and body transport needed to execute
them.

## Tool surface

Use the pinned CPPGM library directly to compile the checked state machines,
poll calls, and cleanup paths. Reuse [PA11](../pa11/README.md)'s object output
and [PA37](../pa37/README.md)'s whole-graph build path. Keep the existing
LowIR text output for diagnostics and execution by the student grader. Do not use a
LowIR text round trip as your compiler's normal object-generation path.

Check `Send` and `Sync` against the initial captures and the values live
at each suspension. A [scoped reference counter](tests/spec/hosted-future-send-scoped/main.rs)
dies before the await. [Keeping it across the await](tests/spec/hosted-future-send-held/main.rs)
prevents the future from implementing `Send`. In a
[bound lending call](tests/spec/hosted-lending-capture-input/main.rs)
the saved receiver precedes the written arguments. A first poll must
recover both the captured total and the increment.

## Check your implementation

Cancel at each suspension state and observe the actual cleanup order.
Test completion, self-reference validity, moved captures, and recursive
async destruction. Include a separate consumer of an imported async
operation. Run native controls to check the selected constructor,
polling, and cleanup behavior.

Run the hosted and source-transport checks with
`make -C pa44 test-hosted test-source-transport` in the student tree. The
hosted checks use the project Rust pin except for the suspending-array
comparison. Install that case's independent oracle with
`rustup toolchain install 1.100.0 --profile minimal`. Rust 1.98.0 can restart
a suspended array element instead of resuming it. This additional toolchain
does not build the graded program or replace PA37's seed.
