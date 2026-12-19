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
        List { items: [None, None, None, None], len: 0 }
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
fn apply<B, F: FnMut(B, u8) -> B>(init: B, mut f: F) -> B {
    f(init, b' ')
}
fn first(list: &List<&[u8]>) -> u8 {
    match list.items[0] {
        Some(word) => word[0],
        None => 0,
    }
}
fn main() {
    let line: &[u8] = b"ab cd ";
    // The accumulator's element type is open when the closure is formed.
    // The body fills it with the captured slice or a reborrow of it, and
    // the caller reads the same type through the fold's result.
    let copied = apply(List::new(), |mut words, c| {
        if c == b' ' {
            words.push(line);
        }
        words
    });
    check(copied.len == 1 && first(&copied) == b'a');
    let annotated = apply(List::new(), |mut words: List<&[u8]>, c| {
        if c == b' ' {
            words.push(line);
        }
        words
    });
    check(annotated.len == 1);
    let owned = [b'x', b'y'];
    let kept = apply(List::new(), |mut words, _| {
        words.push(&owned[0..1]);
        words
    });
    check(kept.len == 1 && first(&kept) == b'x');
    let sliced = Bytes { rest: line }.fold(List::new(), |mut words, c| {
        if c == b' ' {
            words.push(&line[3..5]);
        }
        words
    });
    check(sliced.len == 2 && first(&sliced) == b'c');
    let (words, count, _) = Bytes { rest: line }.fold((List::new(), 0, 0), |(mut words, a, z), c| {
        let end = z + 1;
        if c == b' ' {
            if a != z {
                words.push(&line[a..z]);
            }
            (words, end, end)
        } else {
            (words, a, end)
        }
    });
    check(words.len == 2 && count == 6 && first(&words) == b'a');
}
