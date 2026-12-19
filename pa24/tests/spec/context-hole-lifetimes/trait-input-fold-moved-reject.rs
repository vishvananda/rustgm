enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct List<T> {
    items: [Maybe<T>; 4],
    len: usize,
}
impl<T> List<T> {
    fn new() -> Self {
        List {
            items: [None, None, None, None],
            len: 0,
        }
    }
    fn push(&mut self, value: T) {
        self.items[self.len] = Some(value);
        self.len += 1;
    }
}
trait Iter {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
    fn fold<B, F: FnMut(B, Self::Item) -> B>(mut self, init: B, mut f: F) -> B
    where
        Self: Sized,
    {
        let mut acc = init;
        while let Some(x) = self.next() {
            acc = f(acc, x);
        }
        acc
    }
}
struct Bytes<'a> {
    rest: &'a [u8],
}
impl<'a> Iter for Bytes<'a> {
    type Item = u8;
    fn next(&mut self) -> Maybe<u8> {
        match self.rest {
            [first, rest @ ..] => {
                self.rest = rest;
                Some(*first)
            }
            [] => None,
        }
    }
}
// The receiver fixes Self, and the unique implementation fixes the open
// trait input `C` before its argument is checked, so `&mut u8` coerces to
// `&u8`. The method's own `B` is no trait input: the closure settles it.
trait Fold<C> {
    fn fold_with<B, F: FnMut(B, u8) -> B>(self, offset: C, init: B, f: F) -> B;
}
impl<'a, 'c> Fold<&'c u8> for Bytes<'a> {
    fn fold_with<B, F: FnMut(B, u8) -> B>(mut self, offset: &'c u8, init: B, mut f: F) -> B {
        let mut acc = init;
        while let Some(x) = self.next() {
            acc = f(acc, x + *offset);
        }
        acc
    }
}
fn main() {
    let line: &[u8] = b"ab cd ";
    let mut offset = 0;
    // The closure owns `owned`; the accumulator outlives each call, so it
    // cannot hold a borrow of the closure's own capture.
    let owned = [1u8, 2];
    let words = Bytes { rest: line }.fold_with(&mut offset, List::new(), move |mut words, c| {
        if c == b' ' {
            words.push(&owned[0..1]);
        }
        words
    });
    check(words.len == 2);
}
