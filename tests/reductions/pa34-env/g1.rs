#![no_std]
#[macro_export]
macro_rules! from_g1 { () => { env!("PA34_M") } }
pub fn m() -> &'static str { from_g1!() }
pub fn sh() -> &'static str { env!("PA34_SHARED") }
pub static INC: &str = include_str!(concat!(env!("PA34_DIR"), "/data.txt"));
