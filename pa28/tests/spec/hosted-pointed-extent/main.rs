use std::mem::{align_of_val, size_of_val};

#[repr(C)]
struct Inner<T: ?Sized> {
    tag: u16,
    tail: T,
}

#[repr(C)]
struct Outer<T: ?Sized> {
    head: u32,
    inner: Inner<T>,
}

#[repr(C, align(16))]
struct Payload(u64);

trait Shape {}
impl Shape for Payload {}

static WORDS: Outer<[u16; 3]> = Outer {
    head: 8,
    inner: Inner {
        tag: 7,
        tail: [1, 2, 3],
    },
};
static PAYLOAD: Outer<Payload> = Outer {
    head: 18,
    inner: Inner {
        tag: 17,
        tail: Payload(13),
    },
};

const BYTES: &str = "🦀a";
const SLICE: &Outer<[u16]> = &WORDS;
const OBJECT: &Outer<dyn Shape> = &PAYLOAD;
const SIZE: [usize; 4] = [
    size_of_val(&WORDS.head),
    size_of_val(BYTES),
    size_of_val(SLICE),
    size_of_val(OBJECT),
];
const ALIGN: [usize; 4] = [
    align_of_val(&WORDS.head),
    align_of_val(BYTES),
    align_of_val(SLICE),
    align_of_val(OBJECT),
];

fn main() {
    println!("{:?} {:?}", SIZE, ALIGN);
    let object = std::hint::black_box(OBJECT);
    let slice = std::hint::black_box(SLICE);
    println!(
        "{} {} {} {}",
        size_of_val(slice),
        align_of_val(slice),
        size_of_val(object),
        align_of_val(object)
    );
}
