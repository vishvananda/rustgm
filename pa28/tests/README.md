# PA28 fixture ownership

- The [direct transmute fixture](hosted-direct-transmute.json) checks
  conversions between words and byte-aligned records, a borrowed pointer,
  ownership transfer and a zero-sized input with a side effect. Inspect
  the four leaf bodies for unwanted helper calls before optimization.

- In a [constant transfer](spec/hosted-interior-transfers/main.rs)
  through a shared borrow, check the destination against the original
  allocation. A write inside an `UnsafeCell` can update its contents.
  The bytes before and after the cell remain protected. Check the whole
  range again after a pointer cast or offset.

- Check [row byte counts](spec/hosted-row-sizes/main.rs) at the high
  word boundary and the memory routine declarations used when cloning
  both empty and nonempty vectors. The [fixture](hosted-row-sizes.json)
  checks both optimization levels through the installed compiler.

- Exercise [ordinary and volatile transfers](spec/hosted-compact-bytes/main.rs)
  on a record containing a byte array. Keep both neighboring bytes intact.
  Passing the record to a function through a pointer must preserve the same
  bytes as a direct call, even for sizes such as three or fifteen bytes.

The released `runtime-memory` component publishes `units/runtime-memory.json`
and the reference sidecars of its 323 cases; see the
[release record](../../docs/pa28-runtime-memory-release.md) for its deferred
list. The released `atomic-u32` component publishes `units/atomic-u32.json` and
the sidecars of its 272 cases; see its
[release record](../../docs/pa28-atomic-u32-release.md). Every other family
here is unpublished.

The 83 native observers that expect a normal exit declare
`prelude: tests/prelude/check.rs`. The compiler reads that file's bytes
followed by the fixture's on standard input, as one translation unit;
`prelude/check.rs` defines the `check` function those bodies call and is a byte
copy of the maintainer native harness prelude.

PA28 is closed at its finite contract: `manifest.json` is exactly the union of
the released unit manifests, written by
`python3 scripts/finite_contracts.py compose pa28` and never by hand. It has no
reference receipt of its own; the released units own every sidecar.

Remaining families: atomic source operations and orderings; compare-exchange;
numeric and memory intrinsics; overlap rules.

`unaligned-memory-contract.json` declares the Sized unaligned transfer controls
under `spec/unaligned-memory/` and the native ownership comparisons under
`unaligned-memory-native/`. `unaligned-memory-outcomes.json` binds the checked
inputs and outputs. These development receipts do not activate the assignment.

`backend/` contains independent LowIR capability controls, run by the ignored
`dev/tests/intrinsic_backend.rs` maintainer test. They do not establish Rust
source support or activate a grading contract.

`backend/atomics/contract.json` registers the frozen multi-width, pointer,
boolean and fence matrix, including independent pinned-Rust and validator-only
outcomes. Its [contract notes](backend/atomics/README.md) state the exact
coverage and concurrency limits. All its native tests remain ignored by default.

`spec/volatile/` contains the initial scalar source controls, native comparisons,
retained-effect controls and explicit aggregate/wide-pointer/zero-sized
unsupported boundaries. Every input is declared in `manifest.draft.json`; its
rustc outcome is independent of the frontend outcome. The draft is deliberately
outside the active manifest path until release qualification.

Run the maintainer tests with `--include-ignored` to include the native
comparisons and pinned backend capability probes. Their generated outputs use
`obj/parallel/pa28/`, which must be included in scoped cleanup. Opcode evidence
is disassembled only from bounded executable ELF load-segment payloads, after
checking the pinned ELF64 little-endian x86-64 format and entry point.

Put required regressions here, in the earliest assignment owning all their
features. Register every input in its declared contract manifest; active grading
cases use `manifest.json`, while these planned capability controls retain their
explicit companion manifest. No undiscovered fixtures.

`spec/multiply-overflow/outcomes.json` freezes six source outcomes plus a
156-pair native observer across all12 integer types, with declared mathematical
result bits/flags independently checked against a pinned Rust object. This numeric
intrinsic execution packet follows the source-subtraction ownership in PA28.
