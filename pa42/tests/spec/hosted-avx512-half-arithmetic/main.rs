use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! packed {
    ($call:expr, $reg:ty, $bits:ty, $count:literal, $want:expr) => {{
        assert_eq!(transmute::<$reg, [$bits; $count]>($call), [$want; $count]);
    }};
}

macro_rules! scalar {
    ($call:expr, $reg:ty, $bits:ty, $count:literal, $want:expr, $upper:expr) => {{
        let actual = transmute::<$reg, [$bits; $count]>($call);
        assert_eq!(actual[0], $want);
        assert_eq!(actual[1..], [$upper; $count - 1]);
    }};
}

#[target_feature(enable = "avx512f,avx512vl,avx512fp16")]
fn check() {
    unsafe {
        let a_h128 = transmute::<[u16; 8], __m128h>(black_box([0x4880; 8]));
        let b_h128 = transmute::<[u16; 8], __m128h>(black_box([0x4400; 8]));
        let merge_h128 = transmute::<[u16; 8], __m128h>(black_box([0x4700; 8]));
        packed!(_mm_min_ph(a_h128, b_h128), __m128h, u16, 8, 0x4400);
        packed!(_mm_max_ph(a_h128, b_h128), __m128h, u16, 8, 0x4880);
        scalar!(
            _mm_mask_add_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4a80,
            0x4880
        );
        scalar!(
            _mm_mask_sub_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4500,
            0x4880
        );
        scalar!(
            _mm_mask_mul_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x5080,
            0x4880
        );
        scalar!(
            _mm_mask_div_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4080,
            0x4880
        );
        scalar!(
            _mm_mask_min_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4400,
            0x4880
        );
        scalar!(
            _mm_mask_max_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4880,
            0x4880
        );
        scalar!(
            _mm_mask_sqrt_round_sh::<4>(merge_h128, 1, a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4000,
            0x4880
        );

        let a_h256 = transmute::<[u16; 16], __m256h>(black_box([0x4880; 16]));
        let b_h256 = transmute::<[u16; 16], __m256h>(black_box([0x4400; 16]));
        packed!(_mm256_min_ph(a_h256, b_h256), __m256h, u16, 16, 0x4400);
        packed!(_mm256_max_ph(a_h256, b_h256), __m256h, u16, 16, 0x4880);

        let a_h512 = transmute::<[u16; 32], __m512h>(black_box([0x4880; 32]));
        let b_h512 = transmute::<[u16; 32], __m512h>(black_box([0x4400; 32]));
        packed!(
            _mm512_add_round_ph::<4>(a_h512, b_h512),
            __m512h,
            u16,
            32,
            0x4a80
        );
        packed!(
            _mm512_sub_round_ph::<4>(a_h512, b_h512),
            __m512h,
            u16,
            32,
            0x4500
        );
        packed!(
            _mm512_mul_round_ph::<4>(a_h512, b_h512),
            __m512h,
            u16,
            32,
            0x5080
        );
        packed!(
            _mm512_div_round_ph::<4>(a_h512, b_h512),
            __m512h,
            u16,
            32,
            0x4080
        );
        packed!(
            _mm512_min_round_ph::<4>(a_h512, b_h512),
            __m512h,
            u16,
            32,
            0x4400
        );
        packed!(
            _mm512_max_round_ph::<4>(a_h512, b_h512),
            __m512h,
            u16,
            32,
            0x4880
        );
        packed!(_mm512_sqrt_round_ph::<4>(a_h512), __m512h, u16, 32, 0x4200);

        scalar!(
            _mm_mask_add_round_sh::<4>(merge_h128, black_box(0), a_h128, b_h128),
            __m128h,
            u16,
            8,
            0x4700,
            0x4880
        );
    }
}

fn main() {
    unsafe { check() };
    println!("rounded half arithmetic preserved result bits and scalar upper lanes");
}
