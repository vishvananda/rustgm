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

fn key(n: u32) -> impl Pair<Output = bool> {
    n
}

fn main() {
    let _ = 1 / (key(6).pairs(&key(6)) as u8);
    let _ = 1 / (!key(6).pairs(&key(9)) as u8);
}
