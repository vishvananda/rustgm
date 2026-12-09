use std::cell::UnsafeCell;

const fn change(ascii: u8) -> u32 {
    let owner = UnsafeCell::new([b'A', 0xc3, 0xa9]);
    let bytes: &UnsafeCell<[u8]> = &owner;
    let raw = bytes as *const UnsafeCell<[u8]> as *const UnsafeCell<str>;
    // Both wide views retain the same three bytes and byte alignment. All
    // mutations are to the first ASCII byte, so the UTF-8 suffix stays valid.
    let text = unsafe { &*raw };
    unsafe { text.get().cast::<u8>().write(ascii) };
    let observed = unsafe { &*text.get() }.as_bytes();
    observed[0] as u32 * 100_000
        + observed[1] as u32 * 100
        + observed[2] as u32
        + observed.len() as u32
}

const VALUE: u32 = change(b'B');

fn main() {
    println!("{VALUE} {}", change(std::hint::black_box(b'Z')));
}
