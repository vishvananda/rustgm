#![no_std]
#[macro_export]
macro_rules! from_g1 { () => { env!("PA34_M") } }
pub fn m() -> &'static str { from_g1!() }
pub fn sh() -> &'static str { env!("PA34_SHARED") }
pub static INC: &str = include_str!(concat!(env!("PA34_DIR"), "/data.txt"));
pub static O: [u8; 3] = [
    match option_env!("PA34_E") { Some(s) => b'A' + s.len() as u8, None => b'n' },
    match option_env!("PA34_ABSENT") { Some(_) => b'S', None => b'a' },
    match option_env!("PA34_SHARED") { Some(s) => b'A' + s.len() as u8, None => b'n' },
];
