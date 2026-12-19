enum Maybe<T> { Some(T), None }
use Maybe::{None, Some};
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
trait Iterator {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
    fn map<B, F: FnMut(Self::Item) -> B>(self, f: F) -> Map<Self, F> where Self: Sized {
        Map { iter: self, f }
    }
    fn filter<P: FnMut(&Self::Item) -> bool>(self, predicate: P) -> Filter<Self, P> where Self: Sized {
        Filter { iter: self, predicate }
    }
    fn count(mut self) -> usize where Self: Sized {
        let mut n = 0;
        while let Some(_) = self.next() { n += 1; }
        n
    }
}
struct Map<I, F> { iter: I, f: F }
impl<B, I: Iterator, F: FnMut(I::Item) -> B> Iterator for Map<I, F> {
    type Item = B;
    fn next(&mut self) -> Maybe<B> {
        match self.iter.next() { Some(x) => Some((self.f)(x)), None => None }
    }
}
struct Filter<I, P> { iter: I, predicate: P }
impl<I: Iterator, P: FnMut(&I::Item) -> bool> Iterator for Filter<I, P> {
    type Item = I::Item;
    fn next(&mut self) -> Maybe<I::Item> {
        while let Some(x) = self.iter.next() {
            if (self.predicate)(&x) { return Some(x); }
        }
        None
    }
}
struct Bytes<'a> { items: &'a [u8; 5], at: usize }
impl<'a> Iterator for Bytes<'a> {
    type Item = &'a u8;
    fn next(&mut self) -> Maybe<&'a u8> {
        if self.at < 5 {
            let item = &self.items[self.at];
            self.at += 1;
            Some(item)
        } else {
            None
        }
    }
}
// Each adapter's callable premise names the item of an iterator that
// borrows for the function's own lifetime.
fn parse<'a>(words: impl Iterator<Item = &'a u8>) -> usize {
    words.map(|w| *w).filter(|w| *w != 0).count()
}
fn main() {
    let data = [1u8, 0, 3, 0, 5];
    check(parse(Bytes { items: &data, at: 0 }) == 3);
}
