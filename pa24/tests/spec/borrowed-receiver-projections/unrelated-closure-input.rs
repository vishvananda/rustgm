// `<&mut T as Cursor>::Item` normalizes to `T::Item`, which a closure taking
// `u8` does not accept for an arbitrary `T` (rustc E0631).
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
fn each<I: Cursor, F: FnMut(I::Item)>(_cursor: I, _f: F) {}
fn by_closure<T: Cursor>(cursor: &mut T) {
    each(cursor, |_item: u8| ())
}
fn main() {}
