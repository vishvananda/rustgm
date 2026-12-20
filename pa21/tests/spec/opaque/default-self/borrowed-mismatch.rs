trait Pair<Rhs = Self>: Sized {
    fn pairs(&self, other: &Rhs) -> bool;
}

impl Pair for u32 {
    fn pairs(&self, other: &u32) -> bool {
        *self == *other
    }
}

fn key<T>(_: &T) -> impl Pair {
    8u32
}

fn equal(a: &u32, b: &u16) -> bool {
    key(a).pairs(&key(b))
}

fn main() {
    let _ = 1 / (equal(&6, &6) as u8);
    let _ = 1 / (!equal(&6, &9) as u8);
}
