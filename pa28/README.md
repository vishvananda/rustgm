# RustGM Programming Assignment 28 — Intrinsics and atomics

Extend the typed places and safety checks from [PA27](../pa27/README.md)
with memory intrinsics, volatile access, and `AtomicU32`. Use Rust 1.98.0,
edition 2024, on Linux x86-64 with checked arithmetic and aborting panics.
The [PA28 manifest](tests/manifest.json) defines the memory and atomic
kernels. PA46 carries the broader intrinsic families and symbolic transport
requirements.

## Memory operations

Select the canonical `core::ptr` and `std::ptr` operations by declaration
identity. Keep their safety and constant eligibility separate. Direct and
reified calls must select the same typed operation.

- Implement `read` and `write` at their selected `Sized` types, including
  owned non-Copy values. A read takes an owned snapshot without marking the
  source place moved. A write consumes the incoming value and does not
  destroy the overwritten value. The caller must observe the operation's
  ownership preconditions.
- Implement `read_unaligned` and `write_unaligned` with the same transfer
  semantics. Relax alignment for that one operation. A later dereference
  or reference formation checks its own alignment.
- Implement `copy_nonoverlapping`, overlap-safe `copy`, and `write_bytes`
  as counted transfers. Evaluate their operands once, preserve source
  bytes when the regions overlap in `copy`, and leave overwritten storage
  undropped. A transfer of zero bytes performs no load or store. Preserve
  the address and alignment rules for the selected operation. The
  [union copy](tests/overlapping-memory-native/nonoverlap-invalid-bool-control.rs)
  copies a byte through pointers to `bool` and inspects the result as a
  byte. Loading it as a Boolean would lose bits.
- For supported constant transfers, use symbolic storage. Check the selected
  range, lifetime, write permission, and const context. Preserve initialized
  byte masks and symbolic provenance on raw transfers. A typed load checks
  that the selected bytes are initialized and form a valid value.
- In a [constant transfer](tests/spec/hosted-interior-transfers/main.rs)
  through a shared borrow, check the destination against the original
  allocation. A write inside an `UnsafeCell` can update its contents.
  The bytes before and after the cell remain protected. Check the whole
  range again after a pointer cast or offset.

- Exercise [ordinary and volatile transfers](tests/spec/hosted-compact-bytes/main.rs)
  on a record containing a byte array. Keep both neighboring bytes intact.
  Passing the record to a function through a pointer must preserve the same
  bytes as a direct call, even for sizes such as three or fifteen bytes.

- Support the graded scalar `read_volatile` and `write_volatile` types,
  including thin pointer values. Keep ignored reads observable. Volatile
  calls require unsafe permission and are runtime-only, even in an
  unevaluated branch of a const body. Reifying a callable and calling it
  during constant evaluation are separate checks.

For a source-declared `transmute`, diagnose raw-pointer to integer
transmutes in const functions and associated constants according to the
scoped `ptr_to_integer_transmute_in_consts` level. Keep the transmute's
safety, size and constant-evaluation checks in force.

Lower a [direct transmute](tests/spec/hosted-direct-transmute/main.rs)
at the call site. Evaluate the input once, even when it has size zero.
Preserve the bit pattern and pointer provenance. A scalar that already
has the result representation can keep its value. Use storage with
sufficient alignment when the representations differ, and give aggregate
results their own bytes. Moving the input suppresses its destructor.
The result still drops normally. Keep a callable body for a use that
needs the intrinsic's address.

Use the [PA26 helper naming rule](../pa26/README.md#iteration) for emitted
intrinsic bodies. Check a function address and a direct call to the same
instance. Two units can both have a helper numbered zero. Inspect their
object files with `nm -g` to check that neither exports the private helper.

## Lowering the hosted operations

For [row sizes](tests/spec/hosted-row-sizes/main.rs), use the high word
of the widened unsigned product as in [PA11](../pa11/README.md).
An overflowing multiplication returns the low word and a flag, even
when ordinary arithmetic checks are disabled. Check zero, both operand
orders and the first row count whose byte size exceeds the word.
Cloning a vector of empty rows should skip the element copies.

For [bit scans](tests/spec/hosted-bit-scans/main.rs), a narrow operand
can be widened to a supported word and supplied with a sentinel bit.
The zero result must be the operand's original width. Use the nonzero
intrinsic's precondition only where it holds. A 128-bit input can be
split at the word boundary.

In [memory routines](tests/spec/hosted-memory-routines/main.rs), distinguish
overlap from proven disjointness. Use a fixed object copy for a suitable
constant disjoint transfer. For dynamic counts, use the platform memory
routines with the C calling convention. Keep zero-byte operations safe,
copy the bytes of raw storage without interpreting them as typed values
and retain the effects of volatile operations. Mark the runtime
declarations for `memcpy`, `memmove`, `memset` and `memcmp` with
`unwind=no` and `linkage=c` in the listing and the native object path.
This fact belongs to the compiler's calls to these routines. A Rust
wrapper can still panic while validating its arguments.

[Pointer facts](tests/spec/hosted-parameter-facts/main.rs) must follow from
the type and the calling convention. A pointer to a known-size object
may describe its extent. A unique argument or a fresh result place may
also describe exclusive access. Check interior mutability and pinning
before granting either fact. Raw pointers, empty objects and dynamically
sized pointees require separate treatment.

## AtomicU32

Resolve the canonical `AtomicU32` and atomic `Ordering` identities. The
atomic has its private `u32` storage and a const `new` function. It is
neither Copy nor Clone. Shared references can access the atomic while
ordinary storage and promotion rules still apply. A match on the external
non-exhaustive `Ordering` needs a catch-all arm.

Translate Rust's ordering values explicitly to the backend operation's order
encoding.

| Operation | Allowed orderings |
| --- | --- |
| `load` | Relaxed, Acquire, SeqCst |
| `store` | Relaxed, Release, SeqCst |
| `swap` and all graded `fetch_*` methods | Relaxed, Acquire, Release, AcqRel, SeqCst |
| Compare-exchange success | Relaxed, Acquire, Release, AcqRel, SeqCst |
| Compare-exchange failure | Relaxed, Acquire, SeqCst |

Apply the scoped `invalid_atomic_ordering` lint to direct method calls
using disallowed order variants. An invalid order that reaches execution
aborts. All atomic memory operations in this assignment are runtime-only.
Keep normal receiver alignment and argument-evaluation rules.

Return the previous value from exchange and fetch operations. When the backend
returns the new value for add-and-fetch, recover the old value using wrapping
`u32` arithmetic on the captured result. Use the compare-exchange operation's
observed value to construct the selected `Result<u32, u32>` variant. These
operations need no extra read of the atomic. The weak form may use the strong
operation for this profile.

For bitwise and min/max fetch operations, keep the expected value in the
compare-exchange scratch. A failed attempt updates it and retries without
reevaluating source operands. A successful attempt returns the observed
old value. Even unchanged desired bits require the atomic operation. Min
and max compare unsigned `u32` values. The
[compare-exchange example](tests/spec/atomic-cas-native/strong-matrix.rs)
exercises the legal success and failure orders.

## Run the tests

Use PA11's `rustgm --emit-lowir` interface. Run the PA28 test target from
the repository root.

```sh
make -C pa28 test
```

Use [the PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable)
for executable cases. The student grader checks the declared runtime
outcome and exact diagnostics. Include input preludes for memory observers.
