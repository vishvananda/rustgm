// A `ref mut` binding needs `IndexMut`; this type provides only `Index`.
use core::ops::Index;

struct Shared<T>([T; 2]);

impl<T> Index<usize> for Shared<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.0[i]
    }
}

fn main() {
    let one: usize = 1;
    let mut c = Shared([None, Some(4u8)]);
    match c[one] {
        Some(ref mut x) => *x += 1,
        None => {}
    }
}
