#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn imported_direct(status: i32) -> i32 {
    base::direct::<i32>(status)
}

#[unsafe(no_mangle)]
pub extern "C" fn imported_indirect(status: i32) -> i32 {
    base::indirect::<i32>(status)
}
