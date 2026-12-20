trait Pair<Rhs = Self>: Sized {
    fn pairs(&self, other: &Rhs) -> bool;
}

impl Pair for u32 {
    fn pairs(&self, other: &u32) -> bool {
        *self == *other
    }
}

fn key(n: u32) -> impl Pair {
    n
}

fn second(n: u32) -> impl Pair {
    n
}

fn main() {
    let _ = 1 / (key(6).pairs(&second(6)) as u8);
    let _ = 1 / (!key(6).pairs(&key(9)) as u8);
}
