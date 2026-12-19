// No input accepts an integer, so the literal does not index (E0308).
use core::ops::Index;

struct Key;

struct Keyed<T>([T; 3]);

impl<T> Index<Key> for Keyed<T> {
    type Output = T;
    fn index(&self, _: Key) -> &T {
        &self.0[2]
    }
}

fn main() {
    let keyed = Keyed([1u8, 2, 3]);
    let _ = keyed[1];
}
