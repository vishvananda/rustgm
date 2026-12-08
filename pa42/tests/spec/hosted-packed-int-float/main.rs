#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! bits {
    ($result:expr, $vector:ty, $lane:ty, $count:literal, $expected:expr) => {{
        let observed = unsafe { transmute::<$vector, [$lane; $count]>($result) };
        assert_eq!(observed, [$expected; $count]);
    }};
}

#[target_feature(enable = "avx512f,avx512dq,avx512vl")]
fn convert() {
    let narrow = unsafe { transmute::<[u64; 2], __m128i>(black_box([u64::MAX; 2])) };
    let medium = unsafe { transmute::<[u64; 4], __m256i>(black_box([u64::MAX; 4])) };
    let wide = unsafe { transmute::<[u64; 8], __m512i>(black_box([u64::MAX; 8])) };
    let words = unsafe { transmute::<[u32; 16], __m512i>(black_box([u32::MAX; 16])) };

    unsafe {
        let original = _mm_getcsr();
        let nearest = (original | 0x1f80) & !0x603f;
        _mm_setcsr(nearest);

        bits!(
            _mm_cvtepi64_pd(narrow),
            __m128d,
            u64,
            2,
            0xbff0_0000_0000_0000
        );
        bits!(
            _mm_cvtepu64_pd(narrow),
            __m128d,
            u64,
            2,
            0x43f0_0000_0000_0000
        );
        bits!(
            _mm256_cvtepi64_pd(medium),
            __m256d,
            u64,
            4,
            0xbff0_0000_0000_0000
        );
        bits!(
            _mm256_cvtepu64_pd(medium),
            __m256d,
            u64,
            4,
            0x43f0_0000_0000_0000
        );
        bits!(
            _mm512_cvtepi64_pd(wide),
            __m512d,
            u64,
            8,
            0xbff0_0000_0000_0000
        );
        bits!(
            _mm512_cvtepu64_pd(wide),
            __m512d,
            u64,
            8,
            0x43f0_0000_0000_0000
        );
        bits!(_mm256_cvtepi64_ps(medium), __m128, u32, 4, 0xbf80_0000);
        bits!(_mm256_cvtepu64_ps(medium), __m128, u32, 4, 0x5f80_0000);
        bits!(_mm512_cvtepi64_ps(wide), __m256, u32, 8, 0xbf80_0000);
        bits!(_mm512_cvtepu64_ps(wide), __m256, u32, 8, 0x5f80_0000);
        bits!(
            _mm512_cvt_roundepi32_ps::<4>(words),
            __m512,
            u32,
            16,
            0xbf80_0000
        );
        _mm_setcsr(nearest);
        bits!(
            _mm512_cvt_roundepu32_ps::<4>(words),
            __m512,
            u32,
            16,
            0x4f80_0000
        );
        let precision = _mm_getcsr() & 0x20;
        _mm_setcsr(nearest);
        bits!(
            _mm512_cvt_roundepu64_pd::<9>(black_box(wide)),
            __m512d,
            u64,
            8,
            0x43ef_ffff_ffff_ffff
        );
        bits!(
            _mm512_cvt_roundepu64_ps::<10>(black_box(wide)),
            __m256,
            u32,
            8,
            0x5f80_0000
        );
        bits!(
            _mm512_cvt_roundepu32_ps::<11>(black_box(words)),
            __m512,
            u32,
            16,
            0x4f7f_ffff
        );
        let suppressed = _mm_getcsr() & 0x20;
        _mm_setcsr(original);
        assert_eq!([precision, suppressed], [0x20, 0]);
    }
}

fn main() {
    unsafe { convert() };
    println!("packed signed and unsigned float conversions preserved rounding and precision");
}
