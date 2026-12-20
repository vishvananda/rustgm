enum Choice<T> {
    One(T),
    Empty,
}

use Choice::{One, Empty};

impl<T> Choice<T> {
    fn fallback<F: FnOnce() -> Self>(self, f: F) -> Self {
        match self {
            One(_) => self,
            Empty => f(),
        }
    }
}

struct Row {
    tag: u8,
}

fn pick<'a, 'b>(row: &'a Row, prior: Choice<&'b Row>) -> u8 {
    let backup = || -> Choice<&'a Row> { One(row) };
    match prior.fallback(backup) {
        One(found) => found.tag,
        Empty => 0,
    }
}

fn main() {}
