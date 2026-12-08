#![allow(invalid_reference_casting)]

use std::cell::UnsafeCell;

const INVALID: u32 = {
    let cell = UnsafeCell::new(19u32);
    let pointer = (&cell).get();
    let frozen = unsafe { &*pointer };
    let pointer = (frozen as *const u32).cast_mut();
    unsafe { *pointer = 23 };
    *frozen
};

fn main() {
    assert_eq!(INVALID, 23);
}
