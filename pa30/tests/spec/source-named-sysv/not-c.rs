#![feature(no_core)]
#![no_core]

extern crate base;

pub fn mismatch() -> unsafe extern "C" fn(base::Pair) -> base::Pair {
    base::pointer::<u8>()
}
