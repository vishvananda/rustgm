# Implied bounds of the trait signature in method conformance (PA19)

Original bincode 2.0.1 `de/read.rs` implements
`fn peek_read(&mut self, _: usize) -> Option<&[u8]>` for
`SliceReader<'storage>` as `fn peek_read(&mut self, n: usize) ->
Option<&'storage [u8]>`. rustc 1.98.0 compares an impl method with the trait
method instantiated for the impl, whose late-bound lifetimes are
placeholders. It assumes the well-formedness of that signature's inputs and
output. The receiver `&'r mut SliceReader<'storage>` implies
`'storage: 'r`, so the longer result is a subtype of the trait's. RustGM
compared the two signatures without that assumption and reported "required
lifetime does not outlive its target".

The cases keep to PA19's features: a local `Maybe<T>` replaces `Option`, and
references to `u8` replace byte slices.

- `receiver-implied-result` returns `&'s u8` where the trait returns a
  borrow of `&mut self` or `&self`, and `Maybe<&'s u8>` from an override of a
  provided method. A generic `Holder<'a, T>` returns `&'a T` for `&T`. A
  generic caller dispatches through the trait and the program checks its
  results.
- `unrelated-result` returns `&'s u8` for the method's own `'a`, which no
  input relates to `'s` (E0308).
- `static-result` returns `&'s u8` where the trait promises `&'static u8`
  (E0308).
- `trait-result-caller` keeps the trait's result, a borrow of the cursor,
  after the cursor's scope ends. The impl's longer `&'s u8` does not change
  what a call sees (E0597).

Outcomes were declared when these bytes were written, and the pinned rustc
confirmed them before any RustGM run of these bytes.
