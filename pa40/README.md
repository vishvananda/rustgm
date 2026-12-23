# RustGM Programming Assignment 40 — Panic and unwinding

Extend [PA35](../pa35/README.md)'s panic-abort profile with unwinding.
Reuse [PA17](../pa17/README.md)'s cleanup plans and
[PA30](../pa30/README.md)'s foreign-call rules.

## Required implementation

Retain the selected panic strategy and callable unwind policy during
checking and lowering. In unwind mode, execute required cleanup on
exceptional paths. Run each required destructor exactly once and preserve
the original cleanup ordering. Handle a second panic during unwinding
according to the selected runtime. Keep the existing abort behavior
available.

Use the declared runtime, personality, and cleanup representation.
A replacement that can unwind evaluates its destination before dropping
the old value. Preserve the selected reference across the jump into its
[drop scope](tests/spec/native-unwind/drop-branch.rs). A reborrow on
the other branch cannot conflict with that path. Overwriting the owner
while the selected reference is still needed remains an error.

When [building a large pair](tests/spec/hosted-stack-cleanup/main.rs),
keep earlier borrows and partially initialized fields live across the
call that supplies its second field. If that call unwinds, drop the
first field and the preceding locals in cleanup order.

If a [move happens on only one branch](tests/spec/hosted-conditional-move/main.rs),
unwinding after the join must drop the destination first. Drop the
original in its own scope only on the path where it still owns a value.
Deliver the same payload to the handler on both paths.

When a [record construction fails](tests/spec/hosted-partial-record/main.rs),
clean up only the fields whose initialization completed. When the call
on the right of an assignment unwinds, the old value must still be usable.

Decide which cleanup actions remain after substituting the concrete types
and elaborating drops. In the [generic reader](tests/spec/hosted-resume/main.rs),
both a call and a bounds check can panic. With a `u32` owner the hosted
runtime can unwind straight through the reader. Avoid installing a local
handler just to resume the same exception. With a `Mark` owner, run its
destructor before the caller's guard. Preserve the panic payload in both
instances. When the only remaining action is a single destructor call,
its panic can also propagate directly. If another value still needs
destruction or a replacement still needs storing, complete that work
before resuming. Protect a boundary that must terminate unwinding even
when there are no local destructors.

In [the slice copy example](tests/spec/hosted-copy-cleanup/main.rs),
a length mismatch panics before the copy and a callback can panic after
it. The memory routine itself cannot unwind. Preserve cleanup for the
length check and the callback. The guard must run once on each path,
including the successful zero-length copy.

In [a replacement through a reference](tests/spec/hosted-replacement-unwind/main.rs),
the new value is already available when the old destructor runs. Install
it on either exit from the destructor. After a panic, the next action is
cleanup. Only a normal return can continue to the next statement. If the
only remaining work is a single nonthrowing store, each exit can perform
its own store. This keeps later ordinary calls out of the handler path.
Evaluate the destination and the new value just once. When a single
local goes out of scope without a replacement, the same two exits
apply. Skip the store and keep the outer scope's cleanup on the
exceptional path.

At the start of a drop sequence the pending exception is empty. The
first drop in that same block needs just one call. A loop over array
elements can reach the same call again with a panic pending. In that
case keep dropping the remaining elements in order. On a second panic
terminate immediately. The calls in one sequence can share the handler
for that second panic, but each first panic must resume cleanup at the
correct next element or field.

For an [enum without a custom destructor](tests/spec/hosted-enum-drop-unwind/main.rs),
count the fields that need destruction in each variant. When every
variant has at most one such field, a panic in that field can propagate
directly. If a variant has several, drop the remaining fields before
resuming. A custom destructor adds a step even for a single payload.
Drop the payload if the destructor panics. Multiple cleanup regions in a
body can share one termination block for a second panic. Keep the order
of the first panic's cleanups.

Bind the unwind personality and its COMDAT cell to Rust in hosted
objects. Change only the exact symbol names. The reader also stores
those spellings in byte strings. They must remain ordinary user data.

Implement `C-unwind` interoperability and enforce the selected caller
and callee's unwind boundary. Extend [PA32's `ffi_unwind_calls` check](../pa32/README.md#diagnostics-used-by-core)
to foreign calls that can propagate an unwind through their enclosing
function. Check the required lowering and runtime capabilities with the
pinned CPPGM backend.

## Tool surface

Select the panic profile with `--panic=abort` or `--panic=unwind`. The
default is `abort`. The strategy determines `cfg(panic)` and
`ffi_unwind_calls`. A propagating body reports calls to foreign
`C-unwind` declarations or through `C-unwind` pointers under the scoped
lint policy. A closure uses its own Rust calling convention.

Preserve the strategy in callable and link information. Link and run
unwinding programs through the configured runtime and the host ELF object
backend. The whole-graph unwind profile compiles the original `std` and
`panic_unwind` sources and links the host unwinder. Build the PA40 macro host
with unwinding, even if a PA38 host is cached for the same sources.
Macros can catch their own panic payloads. Unhandled panics report
through the original bridge.

Exercise the runtime arm of `const_eval_select` through both a return and
a panic. The constant arm must still produce the declared compile-time
value. Also invoke a captured `Fn` through a consuming `FnOnce` call.
The adapter owns the closure while the body borrows it. Count one drop
on return and one in a separate run that panics. In the
[capture test](tests/spec/native-unwind/workloads/unwinding.rs), calling
the guard's method captures the whole guard. Reading just its reference
field would leave the guard in the caller.

## Check your implementation

Test a panic with ownership cleanup, a destructor that panics during
unwinding, propagation across a permitted C-unwind boundary, and
abort-mode execution. Test a dependency whose only panics come from
checked arithmetic, indexing or division: they must report through the
runtime's panic functions and unwind into the caller. Observe the
destructor sequence in the running program as well as its termination.

Run `make -C pa40 test` from the repository root. To run just the
native comparisons with a prebuilt compiler, use
`make -C pa40 test-native RUSTGM_TEST_APP=/absolute/path/to/rustgm`.
The [hosted workload manifest](tests/spec/native-unwind/stdlib-unwind.json)
lists the expected output, status and signals.

Run the generic reader separately against the original standard library
sources. Substitute the path to your optimized compiler if needed.

```sh
python3 scripts/storage.py run --prune-under obj/hosted-fixtures -- \
    python3 scripts/check_hosted_fixture.py --app obj/student/release/rustgm \
    --manifest pa40/tests/hosted-resume.json
```

The same [fixture](tests/hosted-resume.json) runs with the installed
standard library in [PA45](../pa45/README.md#reproduce-a-crate-regression).
