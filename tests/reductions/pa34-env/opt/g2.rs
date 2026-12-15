#![no_std]
#[macro_use]
extern crate g1;
pub fn m() -> &'static str { from_g1!() }
pub fn sh() -> &'static str { env!("PA34_SHARED") }
pub fn r() -> &'static str { env!("PA34_ROOT_ONLY") }
pub static O: [u8; 2] = [
    match option_env!("PA34_E") { Some(_) => b'S', None => b'b' },
    match option_env!("PA34_SHARED") { Some(s) => b'A' + s.len() as u8, None => b'n' },
];
