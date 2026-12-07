#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn read_present() -> usize {
    base::present::<u8>() as usize
}

#[unsafe(no_mangle)]
pub extern "C" fn read_absent() -> usize {
    base::absent::<u8>() as usize
}

#[unsafe(no_mangle)]
pub extern "C" fn run_present(input: u8) -> u8 {
    base::call_present::<u8>(input)
}

#[unsafe(no_mangle)]
pub extern "C" fn run_absent(input: u8) -> u8 {
    base::call_absent::<u8>(input)
}
