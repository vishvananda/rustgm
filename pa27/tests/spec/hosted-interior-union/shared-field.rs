#![allow(invalid_reference_casting)]

use std::cell::UnsafeCell;
use std::mem::ManuallyDrop;

#[repr(C)]
union Slot {
    cell: ManuallyDrop<UnsafeCell<u32>>,
    bits: u32,
}

const _: () = {
    let slot = Slot {
        cell: ManuallyDrop::new(UnsafeCell::new(23)),
    };
    let slot_view = &slot;
    let field_view = unsafe { &slot_view.bits };
    let pointer = field_view as *const u32 as *mut u32;
    // The enclosing union view is not frozen. This separate view of its
    // integer field is frozen and cannot inherit the union's permission.
    unsafe { *pointer = 41 };
};

fn main() {}
