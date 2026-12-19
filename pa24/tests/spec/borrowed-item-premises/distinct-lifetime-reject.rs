enum Maybe<T> { Some(T), None }
use Maybe::{None, Some};
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
trait Iterator {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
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
// The premise needs FnMut(&'a u8). A closure taking &'b u8 is a different
// callable even though 'a outlives 'b.
fn total<'a: 'b, 'b, W: Iterator<Item = &'a u8>>(words: W) -> u16 {
    let mut wide = Widen { iter: words, f: |w: &'b u8| *w as u16 };
    let mut sum = 0;
    while let Some(x) = wide.next() { sum += x; }
    sum
}
fn main() {
    let data = [1u8, 0, 3, 0, 5];
    check(total(Bytes { items: &data, at: 0 }) == 9);
}
