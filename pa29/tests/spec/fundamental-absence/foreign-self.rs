use base::{Marker, Tag};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

trait Score {
    fn score(&self) -> u8;
}

impl Score for u8 {
    fn score(&self) -> u8 {
        *self
    }
}

// `u8: Marker` has no implementation in `base`, and `Marker` is fundamental,
// so neither `base` nor a downstream crate can add one: the headers are
// disjoint even though this crate owns neither `u8` nor `Marker`.
impl<T: Marker> Score for T {
    fn score(&self) -> u8 {
        self.mark() + 2
    }
}

fn main() {
    check(5u8.score() == 5);
    check(Tag.score() == 42);
}
