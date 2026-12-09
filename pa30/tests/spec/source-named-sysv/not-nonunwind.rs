#![feature(no_core)]
#![no_core]

extern crate base;

pub fn mismatch() -> unsafe extern "sysv64" fn(i32) -> i32 {
    base::unwind_pointer::<u8>()
}
