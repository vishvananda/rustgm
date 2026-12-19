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
fn first(list: &List<&[u8]>) -> u8 {
    match list.items[0] {
        Some(word) => word[0],
        None => 0,
    }
}
fn main() {
    let line: &[u8] = b"ab cd ";
    let mut offset = 0;
    let sliced = Bytes { rest: line }.fold_with(&mut offset, List::new(), |mut words, c| {
        if c == b' ' {
            words.push(&line[3..5]);
        }
        words
    });
    check(sliced.len == 2 && first(&sliced) == b'c');
    offset = 1;
    let (words, count) =
        Bytes { rest: line }.fold_with(&mut offset, (List::new(), 0), |(mut words, n), c| {
            if c == b'!' {
                words.push(&line[n - 2..n]);
            }
            (words, n + 1)
        });
    check(words.len == 2 && count == 6 && first(&words) == b'a');
    let kept = Bytes { rest: line }.fold_with(&mut offset, List::new(), |mut words, c| {
        if c == b'b' {
            words.push(line);
        }
        words
    });
    check(kept.len == 1 && first(&kept) == b'a');
}
