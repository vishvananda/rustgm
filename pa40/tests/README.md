# PA40 fixture ownership

When a [record construction fails](spec/hosted-partial-record/main.rs),
clean up only the fields whose initialization completed. When the call
on the right of an assignment unwinds, the old value must still be usable.

The [assignment manifest](manifest.json) and [unwind unit](units/unwind.json)
cover panic-profile selection, scoped `ffi_unwind_calls` diagnostics and native
foreign unwinding.

- The C++ observer checks destructor order and termination across C-unwind and
  non-unwinding boundaries, including a second exception and a call that
  unwinds before producing its result. The cases exercise both panic profiles.
- [The hosted workload manifest](spec/native-unwind/stdlib-unwind.json) declares status, output
  and signals for the original Rust runtime. It checks typed panic payloads,
  bounds and overflow guards, normal destruction, compound and array
  cleanup, interrupted expression results, replacing an owned value and
  double panic.
- `drop-branch` replaces a value through a branch-selected reference on each
  path. Its C++ observer sees the original row drop before the replacement.
  `drop-branch-conflict` overwrites the owner before that reference's
  last use and must fail.
- [The stack cleanup program](spec/hosted-stack-cleanup/main.rs)
  builds a pair across a call that can
  unwind. It checks a live borrow across two partial moves and uses
  each destructor to check its own payload and record the drop order.
  The normal path records `4321`. When the second field panics before
  initialization, the cleanup path records `321`. A second drop or a
  missing drop changes the trace. The [companion inventory](companion-inventory.json)
  links its [fixture](hosted-stack-cleanup.json) to PA46's
  [installed-library checks](../../pa46/README.md).
- The macro fixture catches its own typed panic and then returns a token
  stream through the original `proc_macro` bridge.
- The dependency workload builds a library guest whose bodies panic only
  through checked operations: an overflowing multiplication, an
  out-of-bounds slice index and a division by zero, with no generic items,
  macro calls or standard library calls. The program catches each panic and
  prints its message. The `local` case runs the same operations defined in
  the program's own crate as the control.

`scripts/check_pa40_unwind.py --app PATH` runs the native checks under the
storage wrapper. The candidate compiles all Rust sources. The pinned rustc
builds independent oracle programs. Keep outcomes declared before generating
the text references and preserve the hosted graph and script-output hashes.
