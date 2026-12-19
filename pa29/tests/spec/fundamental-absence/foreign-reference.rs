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

impl Score for &u8 {
    fn score(&self) -> u8 {
        **self
    }
}

// `&u8: Marker` is just as knowable as `u8: Marker`.
impl<T: Marker> Score for T {
    fn score(&self) -> u8 {
        self.mark() + 2
    }
}

fn main() {
    let five = 5u8;
    check((&five).score() == 5);
    check(Tag.score() == 42);
}
