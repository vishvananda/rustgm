enum Maybe<T> { Some(T), None }
use Maybe::{None, Some};
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
trait Iterator {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
}
struct Map<I, F> { iter: I, f: F }
impl<B, I: Iterator, F: FnMut(I::Item) -> B> Iterator for Map<I, F> {
    type Item = B;
    fn next(&mut self) -> Maybe<B> {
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
// The item borrows only for 'a. Returning it as 'static escapes.
fn first<'a>(words: impl Iterator<Item = &'a u8>) -> Maybe<&'static u8> {
    let mut items = Map { iter: words, f: |w: &'a u8| w };
    items.next()
}
fn main() {
    let data = [1u8, 0, 3, 0, 5];
    let _ = first(Bytes { items: &data, at: 0 });
}
