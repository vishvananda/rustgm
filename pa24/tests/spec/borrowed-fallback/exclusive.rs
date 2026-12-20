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

fn pick<'a, 'b>(row: &'a mut Row, prior: Choice<&'b mut Row>) -> u8 {
    let backup = || One(row);
    match prior.fallback(backup) {
        One(found) => found.tag,
        Empty => 0,
    }
}

fn main() {
    let mut a = Row { tag: 1 };
    let mut b = Row { tag: 2 };
    let left = pick(&mut a, Empty);
    let right = pick(&mut a, One(&mut b));
    let _ = 1 / ((left == 1 && right == 2) as u8);
}
