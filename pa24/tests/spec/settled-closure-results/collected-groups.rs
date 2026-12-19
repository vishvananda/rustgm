// Each closure collects the items of one group, and only the creator's
// later collection settles the closure's result type. The closure's body
// sees that lifetime in its own frame and the creator proves what the body
// requires of it.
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

#[derive(Clone, Copy)]
struct Group<'a> {
    items: List<&'a u8>,
}

fn ungroup(groups: List<Group<'_>>) -> List<List<&'_ u8>> {
    let lists = groups
        .into_iter()
        .map(|group| group.items.into_iter().collect())
        .collect();
    lists
}

fn ungroup_named<'a, 'b>(groups: List<Group<'a>>, _unrelated: &'b u8) -> List<List<&'a u8>> {
    let lists = groups
        .into_iter()
        .map(|group| group.items.into_iter().collect())
        .collect();
    lists
}

fn total(lists: List<List<&u8>>) -> u8 {
    let mut sum = 0;
    let mut outer = lists.into_iter();
    while let Some(list) = outer.next() {
        let mut inner = list.into_iter();
        while let Some(item) = inner.next() {
            sum += *item;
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
    let (one, two, four) = (1u8, 2u8, 4u8);
    let pair = List { first: Some(&one), second: Some(&two) };
    let single = List { first: Some(&four), second: None };
    let groups = List { first: Some(Group { items: pair }), second: Some(Group { items: single }) };
    check(total(ungroup(groups)) == 7);
    let unrelated = 9u8;
    check(total(ungroup_named(groups, &unrelated)) == 7);
}
