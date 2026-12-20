enum Entry<T> {
    Present(T),
    Absent,
}

fn count(a: &u8, b: Entry<&u8>) {
    let pair: [Entry<&'static u8>; 2] = [Entry::Present(a), b];
    let _ = pair;
}

fn main() {
    let x = 3;
    let y = 5;
    count(&x, Entry::Present(&y));
    count(&x, Entry::Absent);
}
