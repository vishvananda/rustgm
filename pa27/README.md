# RustGM Programming Assignment 27 — Unsafe language

Extend the ownership checks from [PA14](../pa14/README.md), loan checks
from [PA16](../pa16/README.md), and closure captures from
[PA24](../pa24/README.md) with unsafe operations. Use Rust 1.98.0, edition
2024, on Linux x86-64 with checked arithmetic and aborting panics.

[The PA27 manifest](tests/manifest.json) covers unsafe permissions, raw and
packed places, static storage, and runtime unions. PA46 carries the broader
constant pointer and byte provenance, interior mutation, and wide-value
validity requirements.

## Unsafe contexts and diagnostics

- Track unsafe contexts lexically while checking typed bodies. An unsafe block
  supplies permission to descendant expressions and closures. A nested item
  starts its own context. A call to an unsafe function requires permission,
  including selected methods and calls through function pointers.
  Infer an [array of safe and unsafe pointers](tests/spec/callable-safety/array-join.rs)
  with a common unsafe function pointer type, even when the safe pointer comes first.
- Apply the edition's `unsafe_op_in_unsafe_fn` policy to operations in unsafe
  functions. Lexical lint levels for this policy and `static_mut_refs` can
  reach nested items independently of unsafe permission. An explicit unsafe
  block satisfies the unsafe-operation lint. Descendant `allow` or `warn`
  cannot weaken `forbid`.
- Emit warnings with their original source or expansion location. Preserve
  warnings even if a later error rejects the program. Report a use only once.
  Where allowed by a lint, continue normal type, move, initialization, loan,
  layout, and constant eligibility checks.

The [raw dereference in an unsafe function](tests/spec/contexts/raw-fn-body.rs)
and its [expected diagnostic](tests/spec/contexts/raw-fn-body.rs.ref.stderr)
illustrate a passing program with a warning.

## Raw and packed places

Use different typed operations for raw-pointer and reference dereferences.
Check the pointer value before accessing its referent. Unsafe permission is
required for raw loads, stores, and field projections. Enforce pointer
mutability, Copy requirements on by-value reads, and alignment for references.
A plain raw address creates no reference loan or reference alignment promise.
The direct `&raw const *p` and `&raw mut *p` forms can preserve the pointer
without reading its referent.

When a [loop borrows through a raw pointer](tests/spec/native/fresh-raw-borrow.rs),
each evaluation produces a new reference. Follow any reborrows through
locals and pattern bindings. A reference saved from an earlier iteration
can remain live while the next iteration borrows another element. It is
the unsafe code's responsibility to choose disjoint elements. If the loop
instead reuses [one safe reference](tests/spec/native/repeated-safe-borrow.rs),
ordinary loan conflicts apply across iterations and within each iteration.

A slice or `str` built from a data pointer and a length has that length, even
when the pointer starts a longer allocation. Indexing, patterns and later
reborrows use it, as in the
[raw-parts constants](tests/spec/hosted-raw-slice-length/main.rs).
For a pointer into an allocation, all bytes of a published reference
must lie inside that allocation. A zero-length view can start one past
the last element.

When [reborrowing the same slice](tests/spec/hosted-slice-reborrow/main.rs)
through a raw pointer, keep the address and length together. If the reborrow
is the only use of the dereference, copy the two words as a single value
in hosted code. Capture them before any change to the source pointer.
If a later argument redirects that pointer, the earlier argument must
still refer to the original elements with their original length. A
subslice has its own starting address and length. In all cases, the bytes
of the referenced elements stay in place.

In [a table with empty slices](tests/spec/hosted-empty-slice-storage/main.rs),
an empty slice still has a nonnull data pointer aligned for its element
type. For an anonymous zero-length array, the element alignment itself
can serve as the address. This avoids a separate object and relocation
for each empty field in a large constant table. Decide this from the
backing array. A view of a static field or the end of an existing array
must keep its original address. A slice of five zero-sized elements
still has length five.

When an integer supplies the address, preserve its exact bits through
[shared and mutable reborrows](tests/spec/hosted-numeric-empty-reborrow/main.rs).
Check the byte extent separately from the element count, as in
[these constant slices](tests/spec/hosted-numeric-slices/main.rs).
Without an allocation, the extent must be zero. The address must still
be nonnull and aligned. An empty slice of an uninhabited type is valid
because it contains no elements. Even one such element would be invalid.
An [allocation-backed pointer](tests/spec/raw-shared-reference/uninhabited.rs)
also cannot form a reference to an uninhabited value, even at size zero.
When a reference to an array becomes a slice, carry the array length
into the metadata word even if each element occupies zero bytes.
Reading the length needs only the metadata word. Keeping that word
and the address gives no permission to read or write backing bytes.

Access to mutable statics requires unsafe permission. Under edition 2024's
default lint settings, forming an explicit or implicit reference to one is
denied. A raw address is a distinct operation. When an assignment overwrites
an initialized mutable static, run the applicable destruction before storing
the replacement.

Keep packed by-value operations separate from creating references to packed
fields. Form a reference only where its required alignment is guaranteed.
Capture paths stop before a packed field, at a union, or before a raw-pointer
dereference. Retain the full path for checking the actual access. Writing a
raw pointee can capture the pointer by read. Writing the pointer's own slot
instead requires a mutable capture.

Compare [ordinary indexed assignment](../pa26/tests/spec/index-mut/store-order.rs)
with [the mutable-static trace](tests/spec/operators/index-mut/store-order.rs).
Check the order of the right side, index expression and selected method.
For a raw pointer returned through a shared index, distinguish modifying
the [pointee](tests/spec/operators/index-mut/raw-deref-shared.rs) from
modifying the indexed slot. Only the latter needs mutable indexing.

A [returned record](tests/spec/hosted-result-places/main.rs) can initialize
a new field directly when its storage has the required alignment. A packed
field can have weaker alignment. An assignment to an existing value must
allow the call to read the old value before replacing it.

A scalar can stay in a temporary when each read follows a write in
the same block or uses the same incoming parameter on every path.
Account for every use of its storage first. In
[the byte replacement loop](tests/spec/hosted-scalar-slots/main.rs),
a helper writes just one byte of a word through a pointer. Preserve
the other bytes and use the updated word on the next iteration.
A loop can run zero times, and either branch can produce the next
value for the loop. In `copies`, take each snapshot at the point
of the copy. A later write through the pointer changes the live record
and leaves both earlier snapshots intact.

## Destination and aliasing

[Constructing a value in its destination](tests/spec/hosted-direct-objects/main.rs)
can avoid a temporary and a copy. Prove the destination is available
for the whole operation. Evaluate fields in source order and preserve
old values a raw pointer, a destructor or another argument can still
observe. On replacement, finish evaluating the new value before
destroying the old one. Follow both branches of a join and distinguish
a last move from a copy whose source remains live.

In [the copy chain](tests/spec/hosted-copy-chain/main.rs), pass the
selected row to the next call without copying it through another private
slot. Two consecutive transfers of the same bytes can become one when
the intermediate slot has no other use and the endpoints are disjoint.
Use the weaker alignment. Preserve reads at their evaluation points,
including across pointer writes and calls. The windows in `slide` overlap
in both directions. Each assignment must read the entire old row before
writing the new one.

The two-byte input to `pair` has only byte alignment. Preserve that
guarantee when shortening a chain. A pointer into the middle of an
array can start at an odd address. You may retain the full sequence
of snapshots for a weakly aligned object, including copies between
private slots after the initial read.

## Unions

Lay out each union field at offset zero. Initialize exactly the selected field
and share the backing storage across field views. Reading or borrowing a field
requires unsafe permission. Assigning a field follows normal assignment rules.
Different fields overlap for loans, while disjoint subfields of one field can
retain their separate places. A move from a non-Copy field consumes the
containing union. Use the canonical `ManuallyDrop` rules for eligible fields,
and run an explicit union destructor without automatically destroying the
overlapping fields.

For a projected field, apply the union's declared equalities before
checking whether the field is allowed. [`Item = u8`](tests/spec/unions/projected-byte.rs)
allows a byte field. [`Item = Owner`](tests/spec/unions/projected-owner.rs)
requires a wrapper such as `ManuallyDrop` when `Owner` lacks `Copy`.

A reference read from a field written with another pointer type keeps the
stored address and metadata and views that storage at its own pointee type,
as a pointer cast does. A pointer to a slice, a `str` or a struct ending in
one stores its data address and its length as separate words. The reference
must be aligned for its pointee and stay inside its allocation for the
pointee's whole size, prefix included; integer words have no allocation for
it to view. The field of a `repr(transparent)` wrapper around an unsized tail
is the viewed storage itself, as in the
[`str` wrapper](tests/spec/union-reference-views/str-tail.rs).

When the reference views a struct with a sized prefix, a field of that
prefix uses its byte offset from the data address. The slice tail starts
after the prefix and its padding. Keep the pointer's element count for
the tail, including when that count is zero. Check the entire view against
the original allocation when publishing a constant reference, even if the
program never reads its fields. See the [cast](tests/spec/raw-shared-reference/packet-cast.rs)
and [union](tests/spec/union-reference-views/packet-union.rs) examples.

Use the [union length check](tests/spec/union-borrows/length-byte-valid.rs)
to test constant evaluation. On the target, writing `0xab` to byte 1 of a
zero word makes its high byte 171. Use that byte as an array length and
repeat with a different expected length.

## Run the tests

Use the PA11 `rustgm --emit-lowir` interface. Run the PA27 test target from
the repository root.

```sh
make -C pa27 test
```

Use the [PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable)
for executable cases. The manifest declares input preludes where needed, so use
the test target for exact results on those cases.
