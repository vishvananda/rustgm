use std::arch::x86_64::{__cpuid, __cpuid_count, _xgetbv};

#[target_feature(enable = "xsave")]
#[inline(never)]
unsafe fn check_xcr0() -> u64 {
    let low: u32;
    let high: u32;
    unsafe {
        std::arch::asm!(
            ".byte 0x0f, 0x01, 0xd0",
            in("ecx") 0u32,
            lateout("eax") low,
            lateout("edx") high,
            options(nomem, nostack, preserves_flags),
        );
    }
    let observed = unsafe { _xgetbv(0) };
    assert_eq!(observed, (u64::from(high) << 32) | u64::from(low));
    observed
}

fn main() {
    let features = __cpuid(1).ecx;
    const XSAVE_ENABLED: u32 = (1 << 26) | (1 << 27);
    assert_eq!(features & XSAVE_ENABLED, XSAVE_ENABLED);
    let xcr0 = unsafe { check_xcr0() };
    let avx = xcr0 & 0b110 == 0b110 && features & (1 << 28) != 0;
    let avx2 = avx && __cpuid_count(7, 0).ebx & (1 << 5) != 0;
    assert_eq!(std::is_x86_feature_detected!("avx"), avx);
    assert_eq!(std::is_x86_feature_detected!("avx2"), avx2);
    println!("XCR0 and runtime AVX detection agree with CPUID and assembly");
}
