trait Pair<Rhs = Self>: Sized {
    fn pairs(&self, other: &Rhs) -> bool;
}

impl Pair<u16> for u32 {
    fn pairs(&self, other: &u16) -> bool {
        *self == *other as u32
    }
}

fn key(n: u32) -> impl Pair {
    n
}

fn main() {}
