#![feature(no_core, asm_native_fixture)]
#![no_core]

extern crate base;

#[target_feature(enable = "avx512f")]
unsafe fn load(src: usize, address: usize, mask: u8, destination: usize) {
    unsafe {
        *(destination as *mut base::__m128) =
            base::_mm_mask_load_ss(*(src as *const base::__m128), mask, address as *const f32);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn observe_mask(src: usize, address: usize, mask: u8, destination: usize) {
    unsafe { load(src, address, mask, destination) }
}

#[target_feature(enable = "avx512bw")]
unsafe fn fixed(value: u64) -> u64 {
    unsafe { base::fixed_mask::<u8>(value) }
}

#[target_feature(enable = "avx512f")]
unsafe fn named(value: u16) -> u16 {
    unsafe {
        base::clear_masks::<u8>();
        base::named_mask::<u8>(value)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn observe_fixed_mask(value: u64) -> u64 {
    unsafe { fixed(value) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn observe_named_mask(value: u16) -> u16 {
    unsafe { named(value) }
}
