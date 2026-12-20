use core::iter::{Enumerate, Map, Repeat, Zip};
use core::slice::Iter;
type Rows<'a, T, I> =
    Map<Zip<Enumerate<Iter<'a, T>>, Repeat<I>>, fn(((usize, &'a T), I)) -> (&'a T, I)>;
fn pair<T, I: Copy>(((_, value), n): ((usize, &T), I)) -> (&T, I) {
    (value, n)
}
struct Wrap<'a, T, I> {
    rows: Rows<'a, T, I>,
}
fn make<T, I: Copy>(values: &[T], n: I) -> Wrap<'_, T, I> {
    let rows = values
        .iter()
        .enumerate()
        .zip(core::iter::repeat(n))
        .map(pair as _);
    // The field supplies the function pointer type for the cast above.
    Wrap { rows }
}
fn main() {
    assert_eq!(make(&[2u8, 4u8], 42u16).rows.next(), Some((&2, 42)));
}
