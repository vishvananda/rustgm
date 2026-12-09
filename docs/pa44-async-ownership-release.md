# PA44 async ownership

The [handout](../pa44/README.md) and [assignment manifest](../pa44/tests/manifest.json)
define the contract. The course suite has twelve declared receiver cases,
including a C-linked native observer. The hosted suite uses original Rust
library sources and runs the checked state machines as native Linux x86-64
programs. The separate v16 provider and consumer exercise borrowed resumption
and cancellation through the typed source artifact.

## Ownership and cancellation

- Check a retained loan against its original place and lifetime. A pinned
  interior reference points into stable storage during every poll.
- Lower cancellation from each suspension and from completion. Drop only
  initialized parts, in source order, including partial moves and unwind.
- Resolve the actual async call-trait member. A lending call's future keeps
  the receiver borrow while it exists. The consuming call of the same closure
  moves its captured environment into its own future. Its source body and
  output type are shared, but its receiver and future identity are distinct.
- Dispatch async methods through the actual source trait and selected receiver.

## Async destruction

The generated `async_drop_in_place` future runs actual source destructors
when polled. Struct, tuple and fixed-array children retain their cleanup
order across suspension. For an enum, the helper selects the active variant
before cleaning up its fields. A box releases its allocation after the
pointee's async cleanup completes or unwinds.

Dropping the generated helper does not poll it or finish unfinished async
cleanup. If a destructor unwinds, synchronous cleanup runs for the remaining
fields without repeating a completed destructor or re-entering the failed one.

The suspending-array fixture uses Rust 1.100.0 as its independent oracle.
The rest use the project's Rust toolchain. This does not change the
compiler used for PA37 or the original std source input.

## Release checks

Use `make integration-check` and `make test-debug` on the release candidate.
Run the source and reference audits, the independent Rust suites, the native
Pin observer, `make test-hosted-pa44` and `make test-transport-pa44`. Verify
the student export against the packaged reference and independently run
the PA37 stage-1 / stage-2 `-O3` fixed point required by the existing export
workflow.
