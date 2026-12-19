// The two input references have independent lifetimes. The call can borrow
// both tuples for the duration of the comparison.
trait Same {
    fn agrees(&self, other: &Self) -> bool;
}

impl<'a, T> Same for (u32, &'a T) {
    fn agrees(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

fn compare<T>(a: &T, b: &T) -> bool {
    (3u32, a).agrees(&(3u32, b)) && !(4u32, b).agrees(&(5u32, a))
}

fn main() {
    let x = 7;
    let y = 8;
    let _ = 1 / (compare(&x, &y) as u32);
}
