// Each closure collects one row, and nothing in its body names the row's
// collection type. Only the outer collection's element type settles it:
// through the function's result, an annotated local or the outer call's
// type argument.
#[derive(Clone, Copy)]
enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};

trait Iterator {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
    fn map<B, F: FnMut(Self::Item) -> B>(self, f: F) -> Map<Self, F>
    where
        Self: Sized,
    {
        Map { iter: self, f }
    }
    fn collect<C: FromIterator<Self::Item>>(self) -> C
    where
        Self: Sized,
    {
        C::from_iter(self)
    }
}

trait FromIterator<A> {
    fn from_iter<I: Iterator<Item = A>>(iter: I) -> Self;
}

struct Map<I, F> {
    iter: I,
    f: F,
}

impl<B, I: Iterator, F: FnMut(I::Item) -> B> Iterator for Map<I, F> {
    type Item = B;
    fn next(&mut self) -> Maybe<B> {
        match self.iter.next() {
            Some(item) => Some((self.f)(item)),
            None => None,
        }
    }
}

// Holds at most two items.
#[derive(Clone, Copy)]
struct List<T> {
    first: Maybe<T>,
    second: Maybe<T>,
}

struct IntoIter<T> {
    rest: List<T>,
}

impl<T: Copy> List<T> {
    fn into_iter(self) -> IntoIter<T> {
        IntoIter { rest: self }
    }
}

impl<T: Copy> Iterator for IntoIter<T> {
    type Item = T;
    fn next(&mut self) -> Maybe<T> {
        let first = self.rest.first;
        self.rest.first = self.rest.second;
        self.rest.second = None;
        first
    }
}

impl<T> FromIterator<T> for List<T> {
    fn from_iter<I: Iterator<Item = T>>(mut iter: I) -> Self {
        let first = iter.next();
        let second = iter.next();
        List { first, second }
    }
}

fn doubled(rows: List<List<u8>>) -> List<List<u16>> {
    rows.into_iter()
        .map(|row| row.into_iter().map(|n| n as u16 * 2).collect())
        .collect()
}

fn total(lists: List<List<u16>>) -> u16 {
    let mut sum = 0;
    let mut outer = lists.into_iter();
    while let Some(list) = outer.next() {
        let mut inner = list.into_iter();
        while let Some(item) = inner.next() {
            sum += item;
        }
    }
    sum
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
    let pair = List { first: Some(1u8), second: Some(2) };
    let single = List { first: Some(4u8), second: None };
    let rows = List { first: Some(pair), second: Some(single) };
    check(total(doubled(rows)) == 14);
    let widened: List<List<u16>> = rows.into_iter().map(|row| row.into_iter().map(|n| n as u16).collect()).collect();
    check(total(widened) == 7);
    let tripled = rows
        .into_iter()
        .map(|row| row.into_iter().map(|n| n as u16 * 3).collect())
        .collect::<List<List<u16>>>();
    check(total(tripled) == 21);
}
