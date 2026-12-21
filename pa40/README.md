# RustGM Programming Assignment 40 — Panic and unwinding

Extend [PA36](../pa36/README.md)'s panic-abort profile with unwinding.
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

When a [record construction fails](tests/spec/hosted-partial-record/main.rs),
clean up only the fields whose initialization completed. When the call
on the right of an assignment unwinds, the old value must still be usable.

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
