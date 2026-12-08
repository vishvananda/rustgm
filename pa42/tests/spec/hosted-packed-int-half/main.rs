#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! bits {
    ($result:expr, $vector:ty, $count:literal, $expected:expr) => {{
        let observed = unsafe { transmute::<$vector, [u16; $count]>($result) };
        assert_eq!(observed, [$expected; $count]);
    }};
}

#[target_feature(enable = "avx512fp16,avx512vl")]
fn convert() {
    let narrow = unsafe { transmute::<[u16; 8], __m128i>(black_box([u16::MAX; 8])) };
    let medium = unsafe { transmute::<[u16; 16], __m256i>(black_box([u16::MAX; 16])) };
    let wide = unsafe { transmute::<[u16; 32], __m512i>(black_box([u16::MAX; 32])) };

    unsafe {
        let original = _mm_getcsr();
        let nearest = (original | 0x1f80) & !0x603f;
        _mm_setcsr(nearest);
        bits!(_mm_cvtepi16_ph(narrow), __m128h, 8, 0xbc00);
        bits!(_mm_cvtepu16_ph(narrow), __m128h, 8, 0x7c00);
        bits!(_mm256_cvtepi16_ph(medium), __m256h, 16, 0xbc00);
        bits!(_mm256_cvtepu16_ph(medium), __m256h, 16, 0x7c00);
        bits!(_mm512_cvtepi16_ph(wide), __m512h, 32, 0xbc00);
        bits!(_mm512_cvtepu16_ph(wide), __m512h, 32, 0x7c00);
        bits!(_mm256_cvtepi32_ph(medium), __m128h, 8, 0xbc00);
        bits!(_mm256_cvtepu32_ph(medium), __m128h, 8, 0x7c00);
        bits!(_mm512_cvtepi32_ph(wide), __m256h, 16, 0xbc00);
        bits!(_mm512_cvtepu32_ph(wide), __m256h, 16, 0x7c00);
        bits!(_mm512_cvtepi64_ph(wide), __m128h, 8, 0xbc00);
        bits!(_mm512_cvtepu64_ph(wide), __m128h, 8, 0x7c00);
        let overflow = _mm_getcsr() & 8;
        _mm_setcsr(nearest);
        bits!(
            _mm512_cvt_roundepu16_ph::<9>(black_box(wide)),
            __m512h,
            32,
            0x7bff
        );
        bits!(
            _mm512_cvt_roundepu32_ph::<10>(black_box(wide)),
            __m256h,
            16,
            0x7c00
        );
        bits!(
            _mm512_cvt_roundepu64_ph::<11>(black_box(wide)),
            __m128h,
            8,
            0x7bff
        );
        let suppressed = _mm_getcsr() & 8;
        _mm_setcsr(original);
        assert_eq!([overflow, suppressed], [8, 0]);
    }
}

fn main() {
    unsafe { convert() };
    println!("packed integers converted to half at every original width");
}
