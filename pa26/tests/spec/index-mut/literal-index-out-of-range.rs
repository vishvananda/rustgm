// The only input is `u8`, so the literal is a `u8` and 300 is out of range
// (rustc's deny-by-default `overflowing_literals`).
use core::ops::Index;

struct Small<T>([T; 3]);

impl<T> Index<u8> for Small<T> {
    type Output = T;
    fn index(&self, i: u8) -> &T {
        &self.0[i as usize]
    }
}

fn main() {
    let small = Small([1u8, 2, 3]);
    let _ = small[300];
}
