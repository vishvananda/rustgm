const fn shift(s: &[u8], start: usize) -> &[u8] {
    let (_, rest) = s.split_at(start);
    rest
}

const FIRST: &u8 = &add_one(4);

const fn add_one(x: u8) -> u8 {
    let _ = &0u8;
    x + 1
}

const SECOND: &u8 = &add_one(9);

static TAIL: &[u8] = shift("abcdef".as_bytes(), 2);

fn main() {
    assert_eq!(TAIL, b"cdef");
    assert_eq!(*FIRST, 5);
    assert_eq!(*SECOND, 10);
    println!("{} {} {}", TAIL.len(), *FIRST, *SECOND);
}
