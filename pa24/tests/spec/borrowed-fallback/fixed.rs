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

fn pick<'a, 'b: 'a>(row: &'a Row, prior: Choice<&'b Row>) -> u8 {
    let backup = || -> Choice<&'a Row> { One(row) };
    match prior.fallback(backup) {
        One(found) => found.tag,
        Empty => 0,
    }
}

fn main() {
    let a = Row { tag: 1 };
    let b = Row { tag: 2 };
    let left = pick(&a, Empty);
    let right = pick(&a, One(&b));
    let _ = 1 / ((left == 1 && right == 2) as u8);
}
