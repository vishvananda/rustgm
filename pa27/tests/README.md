# PA27 fixture ownership

The [raw borrow loop](spec/native/fresh-raw-borrow.rs) stores references
to distinct enum payloads. Both remain usable after the loop. Moving the
[raw dereference outside the loop](spec/native/repeated-safe-borrow.rs)
makes both indexed borrows use one safe reference. The
[single-iteration case](spec/native/same-raw-borrow.rs) keeps a second
mutable borrow of the same value alive across the pattern. Both must fail.

The [empty slice fixture](hosted-empty-slice-storage.json) checks
the 64-byte alignment of an empty array, a present empty slice alongside
an absent one, and a nonempty field. The zero-length field in `Table`
and the slice starting after the last word have known offsets in the
same static. Check those offsets even when an anonymous empty array
needs no storage. To check scaling, compare tables of 64 and 1,024
separate `&[]` expressions with `readelf -rW`. The table grows by
16 bytes per slice on this target. The number of relocations for the
empty arrays can stay constant.

The [numeric slice fixture](hosted-numeric-slices.json) keeps five distinct
addresses. Check the length during constant evaluation and again when the
program runs. Compare the empty slice of `Never` with the
[one-element rejection](hosted-numeric-slices-element.json).
The other cases reject a [null pointer](hosted-numeric-slices-null.json),
[bad alignment](hosted-numeric-slices-alignment.json) and
[two bytes with no allocation](hosted-numeric-slices-bytes.json).
The [thin reference fixture](hosted-numeric-empty-reborrow.json) checks
the same rule for a 16-byte-aligned empty struct.

A [returned record](spec/hosted-result-places/main.rs) can initialize
a new field directly when its storage has the required alignment. A packed
field can have weaker alignment. An assignment to an existing value must
allow the call to read the old value before replacing it.

[Slice reborrows](hosted-slice-reborrow.json) check that relaying a
complete wide pointer preserves its two words without splitting them.
The program also shortens a string, mutates a subrange and replaces a
slice binding after saving the previous view. Its two-argument call
checks the first length, first element and second length together.
Redirecting the pointer must give 233 (2, 3, 3).

[Shifted constant subslices](hosted-shifted-subslice.json) check that a
shifted subslice of string/byte storage keeps its element offset in both
constant evaluation and lowered static data, and that promoted `const fn`
evaluations across distinct functions keep their indexed operation facts.

[The copy chain example](hosted-copy-chain.json) checks adjacent transfers through a
binding and through both arms of a match. Running the example also checks
a write through a raw pointer between snapshots and overlapping windows
whose starting positions differ by one word. The example also reads
two-byte windows at adjacent addresses.

[Byte replacement](hosted-scalar-slots.json) checks both the addressed
word and the loop variable after zero through four iterations. The
immutable seed has the same value in both branches. The loop variable
depends on the previous iteration. On the target's little-endian layout
the four writes change `0x11223344` into `0x07090708`. The same
fixture takes two copies of a one-field record on either side of a
byte write, then updates another byte. All three values must differ.

The [unsafe places](units/unsafe-places.json) and
[raw pointer validity](units/raw-validity.json) units own the reference
files. The [unsafe places release record](../../docs/pa27-unsafe-places-release.md)
describes the original cases and deferred features.

The `packet` cases in `raw-shared-reference/` and `union-reference-views/`
read both prefix fields and match the slice tail of a constant reference.
They include a nonzero starting offset, an empty payload and a view that
would extend beyond its allocation. In [packet-published](spec/raw-shared-reference/packet-published.rs),
the reference alone is invalid even though no expression reads a field.

The fifteen `spec/capture-native` cases and the passing `spec/union-reference-views`
cases declare `prelude: tests/prelude/check.rs`.
The compiler reads that file's bytes followed by the fixture's on standard
input, as one translation unit; `prelude/check.rs` defines the `check` function
those bodies call and is a byte copy of the maintainer native harness prelude.

PA27 is closed at its finite contract: `manifest.json` is exactly the union of
the released unit manifests, written by
`python3 scripts/finite_contracts.py compose pa27` and never by hand. It has no
reference receipt of its own; the released units own every sidecar. The draft source
programs that no released unit claims are listed in `manifest.draft.json` and
stay unpublished.

Required families: required unsafe contexts; alignment; raw borrows; union reads.

Put required regressions here, in the earliest assignment owning all their
features. Register every draft input before qualification, then publish the
reviewed manifest and generated references together, through a unit release.
The draft does not add a case to the closed contract.
