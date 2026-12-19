// The requirement normalizes to `T::Item`; a fn pointer over `U::Item` names
// a different projection (rustc E0631).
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
fn by_pointer<T: Cursor, U: Cursor>(cursor: &mut T, step: fn(U::Item)) {
    each(cursor, step)
}
fn main() {}
