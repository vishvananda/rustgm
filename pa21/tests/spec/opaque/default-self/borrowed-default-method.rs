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

fn key(n: &u32) -> impl Pair {
    *n
}

fn equal(a: &u32, b: &u32) -> bool {
    !key(a).differs(&key(b))
}

fn main() {
    let _ = 1 / (equal(&6, &6) as u8);
    let _ = 1 / (!equal(&6, &9) as u8);
}
