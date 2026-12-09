use std::collections::{BTreeSet, LinkedList};
use std::ops::{Deref, DerefMut};

struct View(Vec<u8>);
impl Deref for View {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.0 }
}
impl DerefMut for View {
    fn deref_mut(&mut self) -> &mut [u8] { &mut self.0 }
}

fn main() {
    let mut storage = Box::new(View(vec![3, 5, 8, 13, 21, 34]));
    let slice: &mut [u8] = &mut storage;
    slice[1..=3].reverse();
    assert_eq!(&storage[..2], &[3, 13]);
    assert_eq!(&storage[..=2], &[3, 13, 8]);
    assert_eq!(&storage[3..], &[5, 21, 34]);
    assert_eq!(&storage[..], &[3, 13, 8, 5, 21, 34]);
    let list: LinkedList<_> = [1u8, 4, 7, 10].into_iter().collect();
    let mut iter = list.into_iter();
    let front = iter.next().unwrap();
    let back = iter.next_back().unwrap();
    let rest: BTreeSet<_> = iter.rev().chain([4, 2]).collect();
    assert_eq!((front, back, rest.into_iter().sum::<u8>()), (1, 10, 13));
    println!("source range, coercion and owned iterators match");
}
