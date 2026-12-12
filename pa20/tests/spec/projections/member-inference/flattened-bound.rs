enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
trait Iter {
    type Item;
    fn next(&mut self) -> Maybe<Self::Item>;
    fn flatten(self) -> Flatten<Self, <Self::Item as IntoIter>::Iter>
    where
        Self: Sized,
        Self::Item: IntoIter,
    {
        Flatten { outer: self, inner: None }
    }
    fn copied<'a, T: 'a + Copy>(self) -> Copied<Self>
    where
        Self: Sized + Iter<Item = &'a T>,
    {
        Copied { it: self }
    }
}
trait IntoIter {
    type Item;
    type Iter: Iter<Item = Self::Item>;
    fn into_iter(self) -> Self::Iter;
}
struct Slice<'a, T> {
    items: &'a [T],
}
impl<'a, T> Iter for Slice<'a, T> {
    type Item = &'a T;
    fn next(&mut self) -> Maybe<&'a T> {
        match self.items {
            [first, rest @ ..] => {
                self.items = rest;
                Some(first)
            }
            [] => None,
        }
    }
}
struct List<T> {
    items: [T; 2],
}
impl<'a, T> IntoIter for &'a List<T> {
    type Item = &'a T;
    type Iter = Slice<'a, T>;
    fn into_iter(self) -> Slice<'a, T> {
        Slice { items: &self.items }
    }
}
struct Flatten<I, U> {
    outer: I,
    inner: Maybe<U>,
}
impl<I, U> Iter for Flatten<I, U>
where
    I: Iter,
    I::Item: IntoIter<Iter = U, Item = U::Item>,
    U: Iter,
{
    type Item = U::Item;
    fn next(&mut self) -> Maybe<U::Item> {
        loop {
            if let Some(inner) = &mut self.inner {
                if let Some(item) = inner.next() {
                    return Some(item);
                }
            }
            match self.outer.next() {
                Some(next) => self.inner = Some(next.into_iter()),
                None => return None,
            }
        }
    }
}
struct Copied<I> {
    it: I,
}
impl<'a, T: 'a + Copy, I: Iter<Item = &'a T>> Iter for Copied<I> {
    type Item = T;
    fn next(&mut self) -> Maybe<T> {
        match self.it.next() {
            Some(item) => Some(*item),
            None => None,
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
fn total<I: Iter<Item = u8>>(mut it: I) -> u8 {
    let mut sum = 0;
    while let Some(x) = it.next() {
        sum += x;
    }
    sum
}
fn main() {
    // The element type is an open integer when `copied` is looked up on the
    // flattened iterator; only `total`'s bound later makes it `u8`.
    let lists = [List { items: [1, 2] }, List { items: [3, 4] }];
    check(total(Slice { items: &lists }.flatten().copied()) == 10);
}
