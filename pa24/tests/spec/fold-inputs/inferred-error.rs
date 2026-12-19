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
// ron's `consume_all`: the `map` closure's results are `Res<bool, ?E>`, and
// only the fold's accumulator, fixed by the return type, settles `?E`.
fn all_marks(input: &[u8]) -> Res<bool, Error> {
    Bytes { rest: input }
        .map(|b| if b == b'#' { Res::Ok(true) } else { Res::Ok(false) })
        .fold(Res::Ok(true), |acc, x| acc.and_then(|val| x.map(|x| x && val)))
}
fn first_error(input: &[u8]) -> Res<bool, Error> {
    Bytes { rest: input }
        .map(|b| if b == 0 { Res::Err(Error(7)) } else { Res::Ok(b == b'#') })
        .fold(Res::Ok(true), |acc, x| acc.and_then(|val| x.map(|x| x && val)))
}
fn value(result: Res<bool, Error>) -> u8 {
    match result {
        Res::Ok(true) => 1,
        Res::Ok(false) => 2,
        Res::Err(Error(code)) => code,
    }
}
fn main() {
    check(value(all_marks(b"##")) == 1);
    check(value(all_marks(b"#!")) == 2);
    check(value(first_error(b"#\0#")) == 7);
}
