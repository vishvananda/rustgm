use crate::arch::asm;

#[target_feature(enable = "avx512f")]
pub unsafe fn overlap() {
    unsafe { asm!("", out("xmm16") _, out("zmm16") _); }
}
