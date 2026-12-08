#![allow(invalid_reference_casting)]

use std::cell::UnsafeCell;

#[repr(C)]
struct Record<T: ?Sized> {
    header: u64,
    tail: T,
}

const _: () = {
    let backing = UnsafeCell::new(Record {
        header: 17,
        tail: [19u16, 23, 29],
    });
    let cell: &UnsafeCell<Record<[u16]>> = &backing;
    let field = unsafe { &(*cell.get()).header };
    let derived = (field as *const u64).cast_mut();
    unsafe { *derived = 31 };
};

fn main() {}
