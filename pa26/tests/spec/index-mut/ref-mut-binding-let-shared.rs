// A `ref mut` initializer needs `IndexMut`; this type provides only `Index`.
use core::ops::Index;

struct Shared<T>([T; 2]);

impl<T> Index<usize> for Shared<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.0[i]
    }
}

fn main() {
    let zero: usize = 0;
    let mut c = Shared([1u8, 2]);
    let ref mut x = c[zero];
    *x += 1;
}
