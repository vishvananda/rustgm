enum Entry<T> {
    Present(T),
    Absent,
}

fn count<'a, 'b: 'a>(a: &'a u8, b: Entry<&'b u8>) -> [Entry<&'a u8>; 2] {
    let pair = [Entry::Present(a), b];
    pair
}

fn main() {
    let x = 3;
    let y = 5;
    count(&x, Entry::Present(&y));
    count(&x, Entry::Absent);
}
