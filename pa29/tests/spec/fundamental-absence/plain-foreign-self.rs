use base::Plain;

trait Score {
    fn score(&self) -> u8;
}

impl Score for u8 {
    fn score(&self) -> u8 {
        *self
    }
}

// `base` may add `impl Plain for u8` in a compatible release, so the absence
// of that implementation today does not separate the headers.
impl<T: Plain> Score for T {
    fn score(&self) -> u8 {
        self.plain() + 2
    }
}

fn main() {}
