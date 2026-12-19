enum Maybe<T> { Some(T), None }
use Maybe::{None, Some};
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
trait Iterator {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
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
struct Widen<I, F> { iter: I, f: F }
impl<I: Iterator, F: FnMut(I::Item) -> u16> Iterator for Widen<I, F> {
    type Item = u16;
    fn next(&mut self) -> Maybe<u16> {
        match self.iter.next() { Some(x) => Some((self.f)(x)), None => None }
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
fn items<T: Iterator>(all: T) -> usize { all.count() }
// The closures name `'a`, and `Widen` writes the premise's result.
fn total<'a, W: Iterator<Item = &'a u8>>(words: W) -> u16 {
    let mut wide = Widen { iter: words, f: |w: &'a u8| *w as u16 * 100 };
    let mut sum = 0;
    while let Some(x) = wide.next() { sum += x; }
    sum
}
// Mutually outliving lifetimes are equal, so `&'b u8` meets the premise.
fn same<'a: 'b, 'b: 'a, W: Iterator<Item = &'a u8>>(words: W) -> u16 {
    let mut wide = Widen { iter: words, f: |w: &'b u8| *w as u16 };
    let mut sum = 0;
    while let Some(x) = wide.next() { sum += x; }
    sum
}
fn present<'a, W: Iterator<Item = &'a u8>>(words: W) -> usize {
    items(Map { iter: words, f: |w: &'a u8| *w })
}
fn main() {
    let data = [1u8, 0, 3, 0, 5];
    check(total(Bytes { items: &data, at: 0 }) == 900);
    check(same(Bytes { items: &data, at: 0 }) == 9);
    check(present(Bytes { items: &data, at: 0 }) == 5);
}
