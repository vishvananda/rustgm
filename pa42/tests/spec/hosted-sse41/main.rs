use std::{arch::x86_64::*, mem::transmute};

#[target_feature(enable = "sse4.1")]
fn sse41() {
    unsafe {
        let nums = transmute::<_, __m128>([-1.5f32, 2.25, -3.0, 0.25]);
        let rounded = _mm_round_ps::<_MM_FROUND_TO_NEG_INF>(nums);
        assert_eq!(transmute::<_, [f32; 4]>(rounded), [-2.0, 2.0, -3.0, 0.0]);

        let nums = transmute::<_, __m128d>([3.25f64, -1.75]);
        let rounded = _mm_round_pd::<_MM_FROUND_TO_POS_INF>(nums);
        assert_eq!(transmute::<_, [f64; 2]>(rounded), [4.0, -1.0]);

        let first = transmute::<_, __m128>([0, 0x80000000, 0x7fc01234, 0x3f800000u32]);
        let second = transmute::<_, __m128>([-1.25f32, 7.5, 8.5, 11.0]);
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_round_ss::<_MM_FROUND_TO_NEG_INF>(first, second)),
            [0xc0000000, 0x80000000, 0x7fc01234, 0x3f800000]
        );

        let first = transmute::<_, __m128d>([0, 0x7ff8000000123456u64]);
        let second = transmute::<_, __m128d>([1.25f64, 27.0]);
        assert_eq!(
            transmute::<_, [u64; 2]>(_mm_round_sd::<_MM_FROUND_TO_POS_INF>(first, second)),
            [0x4000000000000000, 0x7ff8000000123456]
        );

        let a = transmute::<_, __m128>([1.0f32, 2.0, 3.0, 4.0]);
        let b = transmute::<_, __m128>([10.0f32, 20.0, 30.0, 40.0]);
        assert_eq!(
            transmute::<_, [f32; 4]>(_mm_dp_ps::<0xb5>(a, b)),
            [210.0, 0.0, 210.0, 0.0]
        );
        let c = transmute::<_, __m128d>([5.0f64, 3.0]);
        let d = transmute::<_, __m128d>([2.0f64, 4.0]);
        assert_eq!(
            transmute::<_, [f64; 2]>(_mm_dp_pd::<0x32>(c, d)),
            [0.0, 22.0]
        );

        assert_eq!(
            transmute::<_, [f32; 4]>(_mm_insert_ps::<0x99>(a, b)),
            [0.0, 30.0, 3.0, 0.0]
        );
        let candidates = transmute::<_, __m128i>([31u16, 7, 99, 7, 41, 11, 19, 22]);
        assert_eq!(
            transmute::<_, [u16; 8]>(_mm_minpos_epu16(candidates)),
            [7, 1, 0, 0, 0, 0, 0, 0]
        );

        let mask = transmute::<_, __m128i>([3u64, 0]);
        assert_eq!(
            _mm_testnzc_si128(transmute::<_, __m128i>([1u64, 0]), mask),
            1
        );
        assert_eq!(_mm_testnzc_si128(mask, mask), 0);
        assert_eq!(
            _mm_testnzc_si128(transmute::<_, __m128i>([4u64, 0]), mask),
            0
        );
    }
}

#[target_feature(enable = "avx")]
fn avx() {
    unsafe {
        let a = transmute::<_, __m256>([1.75f32, -1.25, 2.5, -2.5, 8.75, -8.75, 0.75, -0.75]);
        let a = transmute::<_, [u32; 8]>(_mm256_round_ps::<_MM_FROUND_TO_ZERO>(a));
        assert_eq!(
            a,
            [
                0x3f800000, 0xbf800000, 0x40000000, 0xc0000000, 0x41000000, 0xc1000000, 0,
                0x80000000
            ]
        );

        let a = transmute::<_, __m256d>([3.25f64, -1.75, 8.25, -2.75]);
        let a = transmute::<_, [f64; 4]>(_mm256_round_pd::<_MM_FROUND_TO_POS_INF>(a));
        assert_eq!(a, [4.0, -1.0, 9.0, -2.0]);

        let a = transmute::<_, __m256>([1.0f32, 2.0, 3.0, 4.0, 4.0, 3.0, 2.0, 1.0]);
        let b = transmute::<_, __m256>([10.0f32, 20.0, 30.0, 40.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(
            transmute::<_, [f32; 8]>(_mm256_dp_ps::<0xb5>(a, b)),
            [210.0, 0.0, 210.0, 0.0, 14.0, 0.0, 14.0, 0.0]
        );
        let a = transmute::<_, __m256i>([0u64, 0, 1, 0]);
        let mask = transmute::<_, __m256i>([0u64, 0, 1, 4]);
        assert_eq!(_mm256_testnzc_si256(a, mask), 1);
        assert_eq!(_mm256_testnzc_si256(mask, mask), 0);
        let a = transmute::<_, __m256i>([1u64, 0, 0, 0]);
        let mask = transmute::<_, __m256i>([1u64, 0, 4, 0]);
        assert_eq!(_mm256_testnzc_si256(a, mask), 1);
    }
}

fn main() {
    unsafe {
        sse41();
        avx();
    }
    println!("13 SSE4.1 and AVX round, dot, insert, minimum-position and test operations");
}
