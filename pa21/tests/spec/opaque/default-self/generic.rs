trait Pair<Rhs = Self>: Sized {
    fn pairs(&self, other: &Rhs) -> bool;
}

impl Pair for u32 {
    fn pairs(&self, other: &u32) -> bool {
        *self == *other
    }
}

fn key<T: Pair>(n: T) -> impl Pair {
    n
}

fn main() {
    let _ = 1 / (key(6u32).pairs(&key(6u32)) as u8);
    let _ = 1 / (!key(6u32).pairs(&key(9u32)) as u8);
}
