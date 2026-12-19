// As in `dying-capture-fold.rs`, but the fold is a method of a trait with an
// open input that the receiver's unique implementation fixes.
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
    let offset = 0;
    let sliced;
    {
        let owned = [b'x', b'y'];
        let view: &[u8] = &owned;
        sliced = Bytes { rest: b"ab cd " }.fold_with(&offset, List::new(), |mut words, c| {
            if c == b' ' {
                words.push(view);
            }
            words
        });
    }
    check(sliced.len == 2);
}
