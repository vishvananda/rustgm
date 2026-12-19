# Borrowed items in callable premises

Each program writes `Map` and `Filter` adapters whose implementations require
`F: FnMut(I::Item) -> B` and `P: FnMut(&I::Item) -> bool`, and feeds them an
iterator whose bound names the caller's lifetime, `Item = &'a u8`. The
expected outcomes follow rustc 1.98.0 and were confirmed with it before the
references were generated.

`I::Item` normalizes to `&'a u8` through the caller's bound. Inside a premise
it is still the caller's `'a`, including under the binder of the predicate's
elided `&` and of `next`'s receiver. It is not a late-bound slot of either
signature. The three positives chain `map`, `filter` and `count` (the shape of
a real crate's parser), call `next` on the filtered adapter, and pass closures
whose written input names `'a`, or a lifetime that `'a` both outlives and is
outlived by. They execute their assertions.

The two rejections keep the lifetime proof. A closure taking `&'b u8` for a
shorter `'b` is a different callable from the required `FnMut(&'a u8)`, and an
item that borrows for `'a` cannot be returned as `&'static u8`.
