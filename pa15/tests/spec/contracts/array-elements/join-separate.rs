enum Entry<T> {
    Present(T),
    Absent,
}

fn count(a: &u8, b: &u8) {
    let pair = [Entry::Present(a), Entry::Present(b)];
    let _ = pair;
}

fn main() {
    let x = 3;
    let y = 5;
    count(&x, &y);
    count(&x, &x);
}
