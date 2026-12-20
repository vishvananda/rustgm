trait Pair<Rhs = Self>: Sized {
    type Output;
    fn pairs(&self, other: &Rhs) -> Self::Output;
}

impl Pair for u32 {
    type Output = bool;
    fn pairs(&self, other: &u32) -> bool {
        *self == *other
    }
}

fn key(n: &u32) -> impl Pair<Output = bool> {
    *n
}

fn equal(a: &u32, b: &u32) -> bool {
    key(a).pairs(&key(b))
}

fn main() {
    let _ = 1 / (equal(&6, &6) as u8);
    let _ = 1 / (!equal(&6, &9) as u8);
}
