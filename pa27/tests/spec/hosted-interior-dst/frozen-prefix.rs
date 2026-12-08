#![allow(invalid_reference_casting)]

use std::cell::UnsafeCell;

#[repr(C)]
struct Envelope<T: ?Sized> {
    frozen: u32,
    tail: UnsafeCell<T>,
}

const INVALID: u32 = {
    let backing = Envelope {
        frozen: 17,
        tail: UnsafeCell::new([23u32, 29, 37]),
    };
    let view: &Envelope<[u32]> = &backing;
    let pointer = (view as *const Envelope<[u32]>).cast::<u32>().cast_mut();
    unsafe { *pointer = 31 };
    backing.frozen
};

fn main() {
    assert_eq!(INVALID, 31);
}
