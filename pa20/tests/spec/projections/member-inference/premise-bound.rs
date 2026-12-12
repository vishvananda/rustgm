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
fn total<I: Iter<Item = u8>>(mut it: I) -> u8 {
    let mut sum = 0;
    while let Some(x) = it.next() {
        sum += x;
    }
    sum
}
fn main() {
    // `total`'s bound fixes the open integer through `Copied`'s premise.
    let items = [1, 2, 3, 4];
    check(total(Slice { items: &items }.copied()) == 10);
}
