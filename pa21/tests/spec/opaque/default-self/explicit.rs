trait Pair<Rhs = Self>: Sized {
    fn pairs(&self, other: &Rhs) -> bool;
}

impl Pair for u32 {
    fn pairs(&self, other: &u32) -> bool {
        *self == *other
    }
}

fn key(n: u32) -> impl Pair<u32> {
    n
}

fn main() {
    let _ = 1 / (key(6).pairs(&6u32) as u8);
    let _ = 1 / (!key(6).pairs(&9u32) as u8);
}
