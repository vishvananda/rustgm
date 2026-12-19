// The outer collection names only `List<_>`, so nothing settles the
// collection type each closure produces.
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

fn main() {
    let pair = List { first: Some(1u8), second: Some(2) };
    let rows = List { first: Some(pair), second: None };
    let all: List<_> = rows.into_iter().map(|row| row.into_iter().collect()).collect();
    let _ = all;
}
