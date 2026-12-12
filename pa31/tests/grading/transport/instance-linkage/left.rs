#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn second() -> u32 {
    base::pick::<22>()
}
