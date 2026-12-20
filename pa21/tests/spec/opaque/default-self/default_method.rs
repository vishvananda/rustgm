trait Pair<Rhs = Self>: Sized {
    fn pairs(&self, other: &Rhs) -> bool;
    fn differs(&self, other: &Rhs) -> bool {
        !self.pairs(other)
    }
}

impl Pair for u32 {
    fn pairs(&self, other: &u32) -> bool {
        *self == *other
    }
}

fn key(n: u32) -> impl Pair {
    n
}

fn main() {
    let _ = 1 / (key(6).pairs(&key(6)) as u8);
    let _ = 1 / (key(6).differs(&key(9)) as u8);
}
