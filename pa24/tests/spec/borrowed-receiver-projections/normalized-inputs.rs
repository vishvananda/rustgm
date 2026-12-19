// itertools 0.14's `zip_longest.rs` folds through `a.by_ref()` with `&mut f`.
// The callable bound names `<&mut T as Cursor>::Item`; the closure, fn
// pointer, parameter and forwarded premise take `<T as Cursor>::Item`. Both
// normalize to the same type through `impl Cursor for &mut I`.
enum Opt<T> {
    No,
    Yes(T),
}
trait Cursor {
    type Item;
    fn next(&mut self) -> Opt<Self::Item>;
}
impl<I: Cursor> Cursor for &mut I {
    type Item = I::Item;
    fn next(&mut self) -> Opt<I::Item> {
        (**self).next()
    }
}
struct Holder<'a, I>(&'a mut I);
impl<'a, I: Cursor> Cursor for Holder<'a, I> {
    type Item = I::Item;
    fn next(&mut self) -> Opt<I::Item> {
        self.0.next()
    }
}
struct Count(u8);
impl Cursor for Count {
    type Item = u8;
    fn next(&mut self) -> Opt<u8> {
        if self.0 == 0 {
            Opt::No
        } else {
            self.0 -= 1;
            Opt::Yes(self.0)
        }
    }
}
fn fold<I: Cursor, F: FnMut(u8, I::Item) -> u8>(mut cursor: I, mut acc: u8, mut f: F) -> u8 {
    while let Opt::Yes(item) = cursor.next() {
        acc = f(acc, item);
    }
    acc
}
fn by_closure<T: Cursor>(cursor: &mut T) -> u8 {
    fold(cursor, 1, |acc, _item| acc + 2)
}
fn by_sum<T: Cursor<Item = u8>>(cursor: &mut T) -> u8 {
    fold(cursor, 1, |acc, item| acc + item)
}
fn by_holder<T: Cursor>(cursor: &mut T, weight: u8) -> u8 {
    fold(Holder(cursor), 0, |acc, _item| acc + weight)
}
fn by_pointer<T: Cursor>(cursor: &mut T, step: fn(u8, T::Item) -> u8) -> u8 {
    fold(cursor, 0, step)
}
fn by_parameter<T: Cursor>(cursor: &mut T, step: impl FnMut(u8, T::Item) -> u8) -> u8 {
    fold(cursor, 0, step)
}
fn by_forward<T: Cursor, F: FnMut(u8, T::Item) -> u8>(cursor: &mut T, mut step: F) -> u8 {
    let first = fold(&mut *cursor, 0, &mut step);
    first + fold(cursor, 0, &mut step)
}
fn count(acc: u8, _item: u8) -> u8 {
    acc + 1
}
fn check(ok: bool) {
    let values = [0u8];
    let _ = values[if ok { 0 } else { 1 }];
}
fn main() {
    check(by_closure(&mut Count(4)) == 9);
    check(by_sum(&mut Count(4)) == 7);
    check(by_holder(&mut Count(3), 2) == 6);
    check(by_pointer(&mut Count(5), count) == 5);
    check(by_parameter(&mut Count(2), |acc, item| acc + item + 10) == 21);
    check(by_forward(&mut Count(3), |acc, item| acc + item) == 3);
}
