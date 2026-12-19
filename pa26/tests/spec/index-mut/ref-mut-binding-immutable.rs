// `IndexMut` borrows its receiver mutably; `c` is not declared `mut`.
use core::ops::{Index, IndexMut};

struct Chunk<T>([T; 2]);

impl<T> Index<usize> for Chunk<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.0[i]
    }
}

impl<T> IndexMut<usize> for Chunk<T> {
    fn index_mut(&mut self, i: usize) -> &mut T {
        &mut self.0[i]
    }
}

fn main() {
    let one: usize = 1;
    let c = Chunk([None, Some(4u8)]);
    if let Some(ref mut x) = c[one] {
        *x += 1;
    }
}
