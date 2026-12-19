// Two integer inputs leave the literal open. rustc falls back to `i32`,
// which neither implementation accepts (E0277).
use core::ops::Index;

struct Two<T>([T; 3]);

impl<T> Index<u8> for Two<T> {
    type Output = T;
    fn index(&self, i: u8) -> &T {
        &self.0[i as usize]
    }
}

impl<T> Index<u16> for Two<T> {
    type Output = T;
    fn index(&self, i: u16) -> &T {
        &self.0[i as usize]
    }
}

fn main() {
    let two = Two([1u8, 2, 3]);
    let _ = two[1];
}
