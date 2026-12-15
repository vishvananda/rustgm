#![no_std]
#![no_main]
extern crate g1;
extern crate g2;
#[panic_handler]
fn p(_: &core::panic::PanicInfo) -> ! { loop {} }
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let a = [g1::m(), g1::sh(), g1::INC, g2::m(), g2::sh(), g2::r()];
    let mut n = 0;
    for s in a { n += s.len(); }
    n += g1::O[0] as usize + g1::O[1] as usize + g1::O[2] as usize + g2::O[0] as usize + g2::O[1] as usize;
    n as i32
}
