use base::{Marker, Tag};

trait Score {
    fn score(&self) -> u8;
}

impl Score for Tag {
    fn score(&self) -> u8 {
        1
    }
}

// `Tag: Marker` holds, so both headers apply to `Tag`.
impl<T: Marker> Score for T {
    fn score(&self) -> u8 {
        self.mark() + 2
    }
}

fn main() {}
