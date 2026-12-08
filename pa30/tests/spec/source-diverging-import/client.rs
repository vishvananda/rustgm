#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn imported_direct(exit_now: bool, status: i32) -> i32 {
    base::direct::<i32>(exit_now, status)
}

#[unsafe(no_mangle)]
pub extern "C" fn imported_indirect(exit_now: bool, status: i32) -> i32 {
    base::indirect::<i32>(exit_now, status)
}
