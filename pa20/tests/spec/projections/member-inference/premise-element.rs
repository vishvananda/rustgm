enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
trait Iter {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
    fn copied<'a, T: 'a + Copy>(self) -> Copied<Self>
    where
        Self: Sized + Iter<Item = &'a T>,
    {
        Copied { it: self }
    }
}
struct Slice<'a, T> {
    items: &'a [T],
}
impl<'a, T> Iter for Slice<'a, T> {
    type Item = &'a T;
    fn next(&mut self) -> Maybe<&'a T> {
        match self.items {
            [first, rest @ ..] => {
                self.items = rest;
                Some(first)
            }
            [] => None,
        }
    }
}
struct Copied<I> {
    it: I,
}
impl<'a, T: 'a + Copy, I: Iter<Item = &'a T>> Iter for Copied<I> {
    type Item = T;
    fn next(&mut self) -> Maybe<T> {
        match self.it.next() {
            Some(item) => Some(*item),
            None => None,
        }
    }
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    // `Copied`'s `Item` is its header variable `T`, which only the premise
    // `I: Iter<Item = &'a T>` determines: `next` yields the slice's own open
    // integer, and only `+=` on a `u8` later fixes it.
    let items = [1, 2, 3, 4];
    let mut it = Slice { items: &items }.copied();
    let mut sum = 0u8;
    while let Some(x) = it.next() {
        sum += x;
    }
    check(sum == 10);
    check(items[3] / 2 == 2);
}
