use std::cell::UnsafeCell;

const fn words() -> [u32; 4] {
    let storage = UnsafeCell::new([11u32, 17, 23, 31]);
    let cell: &UnsafeCell<[u32]> = &storage;
    let data = cell.get();
    unsafe {
        (*data)[1] = 37;
        (*data)[3] = 51;
    }
    storage.into_inner()
}

const fn bytes() -> [u8; 3] {
    let storage = UnsafeCell::new([2u8, 3, 5]);
    let cell: &UnsafeCell<[u8]> = &storage;
    let data = cell.get();
    unsafe {
        (*data)[0] = 7;
        (*data)[2] = 19;
    }
    storage.into_inner()
}

const WORDS: [u32; 4] = words();
const BYTES: [u8; 3] = bytes();

fn main() {
    assert_eq!(WORDS, [11, 37, 23, 51]);
    assert_eq!(BYTES, [7, 3, 19]);
    assert_eq!(words(), WORDS);
    assert_eq!(bytes(), BYTES);
    println!("slice metadata bounds writes through the actual shared UnsafeCell");
}
