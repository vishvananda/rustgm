trait Choose {
    fn choose(&self, other: &Self) -> Self;
}

impl<'a, T> Choose for (u32, &'a T) {
    fn choose(&self, other: &Self) -> Self {
        (other.0, other.1)
    }
}

fn choose<'a, 'b, T>(a: &'a T, b: &'b T) -> &'a T {
    (3, a).choose(&(3, b)).1
}

fn main() {
    let x = 7;
    let y = 8;
    let _ = choose(&x, &y);
}
