enum Maybe<T> {
    Some(T),
    None,
}
enum Res<T, E> {
    Ok(T),
    Err(E),
}
impl<T, E> Res<T, E> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Res<U, E> {
        match self {
            Res::Ok(value) => Res::Ok(f(value)),
            Res::Err(error) => Res::Err(error),
        }
    }
    fn and_then<U, F: FnOnce(T) -> Res<U, E>>(self, f: F) -> Res<U, E> {
        match self {
            Res::Ok(value) => f(value),
            Res::Err(error) => Res::Err(error),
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
trait Iter {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
    fn map<B, F: FnMut(Self::Item) -> B>(self, f: F) -> Map<Self, F>
    where
        Self: Sized,
    {
        Map { iter: self, f }
    }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(mut self, init: B, mut f: F) -> B
    where
        Self: Sized,
    {
        let mut acc = init;
        while let Maybe::Some(x) = self.next() {
            acc = f(acc, x);
        }
        acc
    }
}
struct Map<I, F> {
    iter: I,
    f: F,
}
impl<B, I: Iter, F: FnMut(I::Item) -> B> Iter for Map<I, F> {
    type Item = B;
    fn next(&mut self) -> Maybe<B> {
        match self.iter.next() {
            Maybe::Some(x) => Maybe::Some((self.f)(x)),
            Maybe::None => Maybe::None,
        }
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
                Maybe::Some(*first)
            }
            [] => Maybe::None,
        }
    }
}
struct Error(u8);

// The mapper borrows a parser whose lifetime belongs to the caller.
// Its error type is still open when the fold supplies the callback binder.
struct Parser<'a> {
    pattern: &'a [u8],
    count: u32,
}

impl<'a> Parser<'a> {
    fn consume(&mut self, b: u8) -> bool {
        self.count += 1;
        b == self.pattern[0]
    }
    fn check(&mut self, input: &[u8]) -> Res<bool, Error> {
        Bytes { rest: input }
            .map(|b| Res::Ok(self.consume(b)))
            .fold(Res::Ok(true), |acc, x| acc.and_then(|val| x.map(|x| x && val)))
    }
}

fn main() {
    let mut p = Parser { pattern: b"#", count: 0 };
    match p.check(b"##") {
        Res::Ok(ok) => check(ok),
        Res::Err(_) => check(false),
    }
    check(p.count == 2);
}
