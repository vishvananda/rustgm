#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn third() -> u32 {
    base::pick::<33>()
}
