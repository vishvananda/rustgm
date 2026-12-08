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

#[target_feature(enable = "avx512f,avx512dq,avx512vl")]
fn convert() {
    unsafe {
        let original = _mm_getcsr();
        let nearest = (original | 0x1f80) & !0x603f;
        _mm_setcsr(nearest);
        let ps128 = transmute::<[f32; 4], __m128>(black_box([2.75; 4]));
        let ps256 = transmute::<[f32; 8], __m256>(black_box([2.75; 8]));
        let ps512 = transmute::<[f32; 16], __m512>(black_box([2.75; 16]));
        let pd128 = transmute::<[f64; 2], __m128d>(black_box([2.75; 2]));
        let pd256 = transmute::<[f64; 4], __m256d>(black_box([2.75; 4]));
        let pd512 = transmute::<[f64; 8], __m512d>(black_box([2.75; 8]));

        observe!(_mm_mask_cvtps_epu32, ps128, __m128i, u32, 4, 4, 0x55, 3);
        observe!(_mm_mask_cvttps_epu32, ps128, __m128i, u32, 4, 4, 0x55, 2);
        observe!(_mm256_mask_cvtps_epu32, ps256, __m256i, u32, 8, 8, 0x55, 3);
        observe!(_mm256_mask_cvttps_epu32, ps256, __m256i, u32, 8, 8, 0x55, 2);
        observe!(
            _mm512_mask_cvtps_epi32,
            ps512,
            __m512i,
            i32,
            16,
            16,
            0x5555,
            3
        );
        observe!(
            _mm512_mask_cvttps_epi32,
            ps512,
            __m512i,
            i32,
            16,
            16,
            0x5555,
            2
        );
        observe!(
            _mm512_mask_cvtps_epu32,
            ps512,
            __m512i,
            u32,
            16,
            16,
            0x5555,
            3
        );
        observe!(
            _mm512_mask_cvttps_epu32,
            ps512,
            __m512i,
            u32,
            16,
            16,
            0x5555,
            2
        );
        observe!(_mm_mask_cvtps_epi64, ps128, __m128i, i64, 2, 2, 0x55, 3);
        observe!(_mm_mask_cvttps_epi64, ps128, __m128i, i64, 2, 2, 0x55, 2);
        observe!(_mm_mask_cvtps_epu64, ps128, __m128i, u64, 2, 2, 0x55, 3);
        observe!(_mm_mask_cvttps_epu64, ps128, __m128i, u64, 2, 2, 0x55, 2);
        observe!(_mm256_mask_cvtps_epi64, ps128, __m256i, i64, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttps_epi64, ps128, __m256i, i64, 4, 4, 0x55, 2);
        observe!(_mm256_mask_cvtps_epu64, ps128, __m256i, u64, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttps_epu64, ps128, __m256i, u64, 4, 4, 0x55, 2);
        observe!(_mm512_mask_cvtps_epi64, ps256, __m512i, i64, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttps_epi64, ps256, __m512i, i64, 8, 8, 0x55, 2);
        observe!(_mm512_mask_cvtps_epu64, ps256, __m512i, u64, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttps_epu64, ps256, __m512i, u64, 8, 8, 0x55, 2);
        observe!(_mm_mask_cvtpd_epi32, pd128, __m128i, i32, 4, 2, 0x55, 3);
        observe!(_mm_mask_cvttpd_epi32, pd128, __m128i, i32, 4, 2, 0x55, 2);
        observe!(_mm_mask_cvtpd_epu32, pd128, __m128i, u32, 4, 2, 0x55, 3);
        observe!(_mm_mask_cvttpd_epu32, pd128, __m128i, u32, 4, 2, 0x55, 2);
        observe!(_mm256_mask_cvtpd_epu32, pd256, __m128i, u32, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttpd_epu32, pd256, __m128i, u32, 4, 4, 0x55, 2);
        observe!(_mm512_mask_cvtpd_epi32, pd512, __m256i, i32, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttpd_epi32, pd512, __m256i, i32, 8, 8, 0x55, 2);
        observe!(_mm512_mask_cvtpd_epu32, pd512, __m256i, u32, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttpd_epu32, pd512, __m256i, u32, 8, 8, 0x55, 2);
        observe!(_mm_mask_cvtpd_epi64, pd128, __m128i, i64, 2, 2, 0x55, 3);
        observe!(_mm_mask_cvttpd_epi64, pd128, __m128i, i64, 2, 2, 0x55, 2);
        observe!(_mm_mask_cvtpd_epu64, pd128, __m128i, u64, 2, 2, 0x55, 3);
        observe!(_mm_mask_cvttpd_epu64, pd128, __m128i, u64, 2, 2, 0x55, 2);
        observe!(_mm256_mask_cvtpd_epi64, pd256, __m256i, i64, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttpd_epi64, pd256, __m256i, i64, 4, 4, 0x55, 2);
        observe!(_mm256_mask_cvtpd_epu64, pd256, __m256i, u64, 4, 4, 0x55, 3);
        observe!(_mm256_mask_cvttpd_epu64, pd256, __m256i, u64, 4, 4, 0x55, 2);
        observe!(_mm512_mask_cvtpd_epi64, pd512, __m512i, i64, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttpd_epi64, pd512, __m512i, i64, 8, 8, 0x55, 2);
        observe!(_mm512_mask_cvtpd_epu64, pd512, __m512i, u64, 8, 8, 0x55, 3);
        observe!(_mm512_mask_cvttpd_epu64, pd512, __m512i, u64, 8, 8, 0x55, 2);

        let invalid = transmute::<[f32; 16], __m512>(black_box([f32::NAN; 16]));
        let merge = transmute::<[u32; 16], __m512i>(black_box([4097; 16]));
        _mm_setcsr(nearest);
        let inactive = _mm512_mask_cvttps_epu32(merge, black_box(0), invalid);
        assert_eq!(transmute::<__m512i, [u32; 16]>(inactive), [4097; 16]);
        let rounded = _mm512_mask_cvt_roundps_epu32::<9>(merge, 1, ps512);
        assert_eq!(transmute::<__m512i, [u32; 16]>(rounded)[0], 2);
        let quiet = _mm512_mask_cvtt_roundps_epu32::<8>(merge, 1, black_box(invalid));
        let quiet = transmute::<__m512i, [u32; 16]>(quiet);
        assert_eq!([quiet[0], quiet[1]], [u32::MAX, 4097]);
        let suppressed = _mm_getcsr() & 0x21;
        let active = _mm512_mask_cvttps_epu32(merge, 1, black_box(invalid));
        assert_eq!(transmute::<__m512i, [u32; 16]>(active)[0], u32::MAX);
        let invalid_status = _mm_getcsr() & 1;
        _mm_setcsr(original);
        assert_eq!([suppressed, invalid_status], [0, 1]);
    }
}

fn main() {
    unsafe { convert() };
    println!("packed single and double conversions preserved integer lanes and exception status");
}
