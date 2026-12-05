use crate::arch::asm;

#[target_feature(enable = "avx512f")]
pub unsafe fn invalid_mask(value: u8) {
    unsafe { asm!("", in("k0") value); }
}
