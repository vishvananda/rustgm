#![feature(const_precise_live_drops)]
#![feature(no_core, const_trait_impl, const_destruct)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn run() -> u8 {
    let pair = base::parts(base::Pair { first: 23u8, second: 57u8 });
    pair.1
}

const FOLDED: u8 = base::parts(base::Pair { first: 23u8, second: 57u8 }).1;

#[unsafe(no_mangle)]
pub extern "C" fn folded() -> u8 {
    FOLDED
}
