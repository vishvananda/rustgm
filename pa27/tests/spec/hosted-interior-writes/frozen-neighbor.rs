#![allow(invalid_reference_casting)]

use std::cell::UnsafeCell;

#[repr(C)]
struct Mixed {
    ordinary: u32,
    cell: UnsafeCell<u32>,
}

const INVALID: u32 = {
    let value = Mixed {
        ordinary: 11,
        cell: UnsafeCell::new(19),
    };
    let shared = &value;
    let neighbor = (shared as *const Mixed).cast::<u32>().cast_mut();
    unsafe { *neighbor = 23 };
    value.ordinary
};

fn main() {
    assert_eq!(INVALID, 23);
}
