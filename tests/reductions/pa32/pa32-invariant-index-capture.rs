#![no_std]

#[derive(Clone, Copy, PartialEq)]
pub struct Key<'a>(core::marker::PhantomData<fn(&'a ()) -> &'a ()>);

struct Table<'a, T = u32>(Key<'a>, T);

impl<'a> Key<'a> {
    fn table<T>(self, value: T) -> Table<'a, T> {
        Table(self, value)
    }
}

impl<'a, T> core::ops::Index<Key<'a>> for Table<'a, T> {
    type Output = T;

    fn index(&self, _: Key<'a>) -> &T {
        &self.1
    }
}

pub fn read<'a, 'b>(key: Key<'a>, other: Key<'b>) -> u32 {
    let table = key.table(7u32);
    #[cfg(unrelated)]
    let key = other;
    let get = || table[key];
    get()
}

impl<'a, T: Copy> Table<'a, T> {
    fn view(&self) -> Table<'a, T> {
        Table(self.0, self.1)
    }
}

fn with_table<'a>(key: Key<'a>, f: impl FnOnce(&mut Table<'a>) -> u32) -> u32 {
    f(&mut key.table(7u32))
}

pub fn captured<'a, 'b>(key: Key<'a>, other: Key<'b>) -> u32 {
    let view = key.table(7u32).view();
    #[cfg(unrelated_callback)]
    let key = other;
    with_table(key, |table| table[view.0])
}

pub fn inferred<'a, 'b>(key: Key<'a>, other: Key<'b>) -> u32 {
    let table = key.table(7u32);
    let get = |index| table[index];
    #[cfg(unrelated_inferred)]
    let key = other;
    get(key)
}

pub fn nested<'a, 'b>(key: Key<'a>, other: Key<'b>) -> u32 {
    let indices = key.table(other).view();
    #[cfg(unrelated_nested)]
    let other = key;
    let values = other.table(7u32);
    let get = || values[indices[key]];
    get()
}

impl<'a> Key<'a> {
    fn validated<'s>(self, _: &'s [u32]) -> &'s [Key<'a>] {
        &[]
    }

    fn first<T: Copy>(self, slice: &[T]) -> Table<'a, T> {
        Table(self, slice[0])
    }
}

pub fn sliced<'a, 'b>(key: Key<'a>, other: Key<'b>, raw: &[u32]) -> u32 {
    #[cfg(not(unrelated_slice))]
    let other = key;
    let indices = key.first(other.validated(raw));
    with_table(key, |table| table[indices[key]])
}

pub fn check<'a, 'b>(key: Key<'a>, other: Key<'b>) -> bool {
    let view = Some(key.table(7u32));
    let test = |index| view.is_some_and(|table| table[index] != 0);
    #[cfg(unrelated_inner)]
    let key = other;
    test(key)
}

pub fn named<'a, 'b>(key: Key<'a>, other: Key<'b>) -> u32 {
    let table = key.table(7u32);
    #[cfg(unrelated_named)]
    let table = other.table(7u32);
    let get = |index: Key<'a>| table[index];
    get(key)
}

pub fn contains<'a, 'b>(key: Key<'a>, other: Key<'b>, data: &mut [Key<'a>; 2]) -> bool {
    #[cfg(unrelated_element)]
    let key = other;
    data.iter().any(|&item| item == key)
}
