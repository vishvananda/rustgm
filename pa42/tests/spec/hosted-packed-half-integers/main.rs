#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! observe {
    ($operation:ident, $source:expr, $result:ty, $lane:ty, $width:literal, $active:literal, $mask:literal, $converted:literal) => {{
        let merge = transmute::<[$lane; $width], $result>(black_box([4097; $width]));
        let value = transmute::<$result, [$lane; $width]>($operation(merge, $mask, $source));
        for index in 0..$width {
            let expected = if index >= $active {
                0
            } else if index % 2 == 0 {
                $converted
            } else {
                4097
            };
            assert_eq!(value[index], expected);
        }
    }};
}

#[target_feature(enable = "avx512f,avx512dq,avx512vl,avx512fp16")]
fn convert() {
    unsafe {
        let original = _mm_getcsr();
        let nearest = (original | 0x1f80) & !0x603f;
        _mm_setcsr(nearest);
        let ph128 = transmute::<[u16; 8], __m128h>(black_box([0x4180; 8]));
        let ph256 = transmute::<[u16; 16], __m256h>(black_box([0x4180; 16]));
        let ph512 = transmute::<[u16; 32], __m512h>(black_box([0x4180; 32]));

        observe!(_mm_mask_cvtph_epi16, ph128, __m128i, i16, 8, 8, 0x55, 3);
        observe!(_mm_mask_cvttph_epi16, ph128, __m128i, i16, 8, 8, 0x55, 2);
        observe!(_mm_mask_cvtph_epu16, ph128, __m128i, u16, 8, 8, 0x55, 3);
        observe!(_mm_mask_cvttph_epu16, ph128, __m128i, u16, 8, 8, 0x55, 2);
        observe!(
            _mm256_mask_cvtph_epi16,
            ph256,
            __m256i,
            i16,
            16,
            16,
            0x5555,
            3
        );
        observe!(
            _mm256_mask_cvttph_epi16,
            ph256,
            __m256i,
            i16,
            16,
            16,
            0x5555,
            2
        );
        observe!(
            _mm256_mask_cvtph_epu16,
            ph256,
            __m256i,
            u16,
            16,
            16,
            0x5555,
            3
        );
        observe!(
            _mm256_mask_cvttph_epu16,
            ph256,
            __m256i,
            u16,
            16,
            16,
            0x5555,
            2
        );
        observe!(
            _mm512_mask_cvtph_epi16,
            ph512,
            __m512i,
            i16,
            32,
            32,
            0x5555_5555,
            3
        );
        observe!(
            _mm512_mask_cvttph_epi16,
            ph512,
            __m512i,
            i16,
            32,
            32,
            0x5555_5555,
            2
        );
        observe!(
            _mm512_mask_cvtph_epu16,
            ph512,
            __m512i,
            u16,
            32,
            32,
            0x5555_5555,
            3
        );
        observe!(
            _mm512_mask_cvttph_epu16,
            ph512,
            __m512i,
            u16,
            32,
            32,
            0x5555_5555,
            2
        );
        observe!(_mm_mask_cvtph_epi32, ph128, __m128i, i32, 4, 4, 0x55, 3);
        observe!(_mm_mask_cvttph_epi32, ph128, __m128i, i32, 4, 4, 0x55, 2);
        observe!(_mm_mask_cvtph_epu32, ph128, __m128i, u32, 4, 4, 0x55, 3);
        observe!(_mm_mask_cvttph_epu32, ph128, __m128i, u32, 4, 4, 0x55, 2);
        observe!(_mm256_mask_cvtph_epi32, ph128, __m256i, i32, 8, 8, 0x55, 3);
        observe!(_mm256_mask_cvttph_epi32, ph128, __m256i, i32, 8, 8, 0x55, 2);
        observe!(_mm256_mask_cvtph_epu32, ph128, __m256i, u32, 8, 8, 0x55, 3);
        observe!(_mm256_mask_cvttph_epu32, ph128, __m256i, u32, 8, 8, 0x55, 2);
        observe!(
            _mm512_mask_cvtph_epi32,
            ph256,
            __m512i,
            i32,
            16,
            16,
            0x5555,
            3
        );
        observe!(
            _mm512_mask_cvttph_epi32,
            ph256,
            __m512i,
            i32,
            16,
            16,
            0x5555,
            2
        );
        observe!(
            _mm512_mask_cvtph_epu32,
            ph256,
            __m512i,
            u32,
            16,
            16,
            0x5555,
            3
        );
        observe!(
            _mm512_mask_cvttph_epu32,
            ph256,
            __m512i,
            u32,
            16,
            16,
            0x5555,
            2
        );
        observe!(_mm_mask_cvtph_epi64, ph128, __m128i, i64, 2, 2, 0x55, 3);
        observe!(_mm_mask_cvttph_epi64, ph128, __m128i, i64, 2, 2, 0x55, 2);
        observe!(_mm_mask_cvtph_epu64, ph128, __m128i, u64, 2, 2, 0x55, 3);
        observe!(_mm_mask_cvttph_epu64, ph128, __m128i, u64, 2, 2, 0x55, 2);
        observe!(_mm256_mask_cvtph_epi64, ph128, __m256i, i64, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttph_epi64, ph128, __m256i, i64, 4, 4, 0x55, 2);
        observe!(_mm256_mask_cvtph_epu64, ph128, __m256i, u64, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttph_epu64, ph128, __m256i, u64, 4, 4, 0x55, 2);
        observe!(_mm512_mask_cvtph_epi64, ph128, __m512i, i64, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttph_epi64, ph128, __m512i, i64, 8, 8, 0x55, 2);
        observe!(_mm512_mask_cvtph_epu64, ph128, __m512i, u64, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttph_epu64, ph128, __m512i, u64, 8, 8, 0x55, 2);

        let invalid = transmute::<[u16; 32], __m512h>(black_box([0x7e00; 32]));
        let merge = transmute::<[i16; 32], __m512i>(black_box([4097; 32]));
        let fractional = transmute::<[u16; 32], __m512h>(black_box([0xc180; 32]));
        _mm_setcsr(nearest);
        let rounded = _mm512_mask_cvt_roundph_epi16::<9>(merge, 1, fractional);
        assert_eq!(transmute::<__m512i, [i16; 32]>(rounded)[0], -3);
        let quiet = _mm512_mask_cvtt_roundph_epi16::<8>(merge, 1, invalid);
        let quiet = transmute::<__m512i, [i16; 32]>(quiet);
        assert_eq!([quiet[0], quiet[1]], [i16::MIN, 4097]);
        let suppressed = _mm_getcsr() & 0x21;
        let active = _mm512_mask_cvttph_epi16(merge, 1, black_box(invalid));
        assert_eq!(transmute::<__m512i, [i16; 32]>(active)[0], i16::MIN);
        let invalid_status = _mm_getcsr() & 1;
        _mm_setcsr(original);
        assert_eq!([suppressed, invalid_status], [0, 1]);
    }
}

fn main() {
    unsafe { convert() };
    println!("packed half conversions preserved integer lanes and exception status");
}
