#![no_std]
#[macro_use]
extern crate g1;
pub fn m() -> &'static str { from_g1!() }
pub fn sh() -> &'static str { env!("PA34_SHARED") }
pub fn r() -> &'static str { env!("PA34_ROOT_ONLY") }
