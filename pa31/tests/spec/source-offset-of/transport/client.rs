#![feature(no_core, offset_provider)]
#![no_core]

extern crate base;

const CTFE_SMALL: usize = base::nested::<u32>();
const CTFE_LARGE: usize = base::nested::<u64>();

#[unsafe(no_mangle)]
pub extern "C" fn ctfe_small() -> usize {
    CTFE_SMALL
}

#[unsafe(no_mangle)]
pub extern "C" fn ctfe_large() -> usize {
    CTFE_LARGE
}

#[unsafe(no_mangle)]
pub extern "C" fn native_small() -> usize {
    base::nested_runtime::<u32>()
}

#[unsafe(no_mangle)]
pub extern "C" fn native_large() -> usize {
    base::nested_runtime::<u64>()
}
