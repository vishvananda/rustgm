impl Clone for u16 {
    fn clone(&self) -> Self { *self }
}
impl Copy for u16 {}

impl Clone for u64 {
    fn clone(&self) -> Self { *self }
}
impl Copy for u64 {}

#[cfg(not(older_profile))]
#[target_feature(enable = "avx512bw")]
pub unsafe fn fixed_mask<T>(value: u64) -> u64 {
    let result: u64;
    unsafe {
        asm!(
            "kmovq k2, k1",
            in("k1") value,
            lateout("k2") result,
            options(pure, nomem, nostack, preserves_flags),
        );
    }
    result
}

#[cfg(not(older_profile))]
#[target_feature(enable = "avx512f")]
pub unsafe fn named_mask<T>(value: u16) -> u16 {
    let result: u16;
    unsafe {
        asm!(
            "kmovw {result}, {value}",
            result = out(kreg) result,
            value = in(kreg) value,
            options(pure, nomem, nostack, preserves_flags),
        );
    }
    result
}

#[cfg(not(older_profile))]
#[target_feature(enable = "avx512f")]
pub unsafe fn clear_masks<T>() {
    unsafe {
        asm!(
            "kmovw k0, eax",
            "kmovw {scratch}, eax",
            scratch = out(kreg) _,
            out("k0") _,
            in("rax") 0u64,
            options(nomem, nostack, preserves_flags),
        );
    }
}
