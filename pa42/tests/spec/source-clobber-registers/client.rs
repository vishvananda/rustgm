#![feature(no_core, asm_native_fixture)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
unsafe extern "C" fn rg_special_clobbers(destination: *mut f64, value: u32) -> u32 {
    unsafe { base::write_one::<u8>(destination) };
    value
}
