# PA40 panic and unwinding

The x86-64 Linux whole-graph profile uses the original Rust 1.98.0 `std`,
`panic_unwind`, `unwind` and `proc_macro` sources. Cargo plans the
`std,panic_unwind` graph with the `panic-unwind` build-std feature. The
[frozen unit graph](../pa40/hosted/std.json) retains Cargo's unit and dependency
order. Source locations are relative to normalized sysroot and registry roots.
The [recorded configuration](../pa40/hosted/configuration.json) binds that
graph to the original std and libc build scripts' stdout from the pinned
toolchain. RustGM compiles the graph, CPPGM emits the object, and the host
linker supplies the C runtime and libgcc.

The compiler uses checked exceptional successors for calls, guard failures
and normal destruction. A failed call leaves its result uninitialized. If
normal destruction panics, the remaining cleanup continues in order.
The cleanup transitions preserve ownership through a panicking replacement
and end the result of an interrupted expression. A second panic invokes the
original runtime's terminate-on-cleanup path. Constant evaluation consumes
its own reached cleanup and ignores native exceptional successors.

The pinned CPPGM x86-64 ELF object backend uses
`__gxx_personality_v0` for its Itanium exception tables. The native link plan
identifies Rust's source-owned personality for the whole graph. The driver
retargets the personality and its DWARF reference inside the Rust object
before linking. External C++ objects retain their own bindings.

The [assignment manifest](../pa40/tests/manifest.json) covers panic cfgs,
the scoped foreign-unwind lint and LowIR. The native grader compares actual
termination and destructor output with pinned rustc, using both panic
profiles for C++ exception controls and using original `panic_unwind` for
Rust panic payloads, guard failures and cleanup. A procedural-macro fixture
catches a typed panic inside the macro and completes the expansion through
the original bridge.
