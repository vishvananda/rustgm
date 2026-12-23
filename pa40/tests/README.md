# PA40 fixture ownership

The [conditional move](hosted-conditional-move.json) prints the drops
followed by the caught payload. Moving tag 1 into the last binding
gives `124`. Initializing it with tag 3 leaves tag 1 alive and gives
`3214`.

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
- [Replacing an item](spec/hosted-replacement-unwind/main.rs) tests
  both exits from the old item's destructor. Even after the panic the
  caller sees item 2, but the statement following the assignment runs
  only on success. The log records the old item, guard and replacement
  in that order. The [hosted fixture](hosted-replacement-unwind.json)
  also drops a local at the end of an inner scope. A panic must skip
  the next statement and still drop the outer guard. Check the payload
  and log at both optimization levels.
- [The generic reader](spec/hosted-resume/main.rs) runs a successful read,
  an out-of-bounds access and a panic carrying `37u32` for each of two
  owner types. The caller records `1` for the integer owner and `21` for
  the guard. Check the [hosted fixture](hosted-resume.json) and inspect
  the two instances before backend optimization. Only the guard needs
  a local cleanup on the call and bounds-check paths. A final pair
  of calls makes a destructor panic with `53u32`. Check the same traces
  when that destructor runs alone and when another drop must follow it.
  In `check_sequence`, a nested tuple and array always drop in order
  `123456`. Each of the six destructors takes a turn panicking. Check
  that the caller receives its number after all six drops finish.
  The byte strings spelling the old personality and its COMDAT cell
  must retain their leading underscores after the object is linked.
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
  links its [fixture](hosted-stack-cleanup.json) to PA45's
  [installed-library checks](../../pa45/README.md).
- [The slice copy](spec/hosted-copy-cleanup/main.rs) checks a panic
  before and after a non-unwinding memory routine. The [fixture](hosted-copy-cleanup.json)
  checks the declaration, an indirect call and the guard's drop count.
- [The enum drop unwind program](spec/hosted-enum-drop-unwind/main.rs)
  checks unwinding from a single-payload enum variant, sibling-field cleanup
  when a multi-payload variant's first destructor panics, field cleanup
  after a custom destructor panics and reverse drop order across nested
  scopes. Its [fixture](hosted-enum-drop-unwind.json) is linked
  from the [companion inventory](companion-inventory.json).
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
