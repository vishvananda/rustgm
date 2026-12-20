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

fn pick<'a, 'b>(row: &'a mut Row, prior: Choice<&'b mut Row>) -> &'a mut Row {
    let backup = || One(row);
    match prior.fallback(backup) {
        One(found) => found,
        Empty => loop {},
    }
}

fn main() {}
