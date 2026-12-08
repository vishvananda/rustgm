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

#[target_feature(enable = "avx512f,avx512vl")]
fn check() {
    unsafe {
        let a_s128 = transmute::<[u32; 4], __m128>(black_box([0x41100000; 4]));
        let b_s128 = transmute::<[u32; 4], __m128>(black_box([0x40800000; 4]));
        let merge_s128 = transmute::<[u32; 4], __m128>(black_box([0x40e00000; 4]));
        scalar!(
            _mm_mask_add_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x41500000,
            0x41100000
        );
        scalar!(
            _mm_mask_sub_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x40a00000,
            0x41100000
        );
        scalar!(
            _mm_mask_mul_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x42100000,
            0x41100000
        );
        scalar!(
            _mm_mask_div_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x40100000,
            0x41100000
        );
        scalar!(
            _mm_mask_min_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x40800000,
            0x41100000
        );
        scalar!(
            _mm_mask_max_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x41100000,
            0x41100000
        );
        scalar!(
            _mm_mask_sqrt_round_ss::<4>(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x40000000,
            0x41100000
        );

        let a_s512 = transmute::<[u32; 16], __m512>(black_box([0x41100000; 16]));
        let b_s512 = transmute::<[u32; 16], __m512>(black_box([0x40800000; 16]));
        packed!(
            _mm512_add_round_ps::<4>(a_s512, b_s512),
            __m512,
            u32,
            16,
            0x41500000
        );
        packed!(
            _mm512_sub_round_ps::<4>(a_s512, b_s512),
            __m512,
            u32,
            16,
            0x40a00000
        );
        packed!(
            _mm512_mul_round_ps::<4>(a_s512, b_s512),
            __m512,
            u32,
            16,
            0x42100000
        );
        packed!(
            _mm512_div_round_ps::<4>(a_s512, b_s512),
            __m512,
            u32,
            16,
            0x40100000
        );
        packed!(
            _mm512_min_round_ps::<4>(a_s512, b_s512),
            __m512,
            u32,
            16,
            0x40800000
        );
        packed!(
            _mm512_max_round_ps::<4>(a_s512, b_s512),
            __m512,
            u32,
            16,
            0x41100000
        );
        packed!(
            _mm512_sqrt_round_ps::<4>(a_s512),
            __m512,
            u32,
            16,
            0x40400000
        );

        let a_d128 = transmute::<[u64; 2], __m128d>(black_box([0x4022000000000000; 2]));
        let b_d128 = transmute::<[u64; 2], __m128d>(black_box([0x4010000000000000; 2]));
        let merge_d128 = transmute::<[u64; 2], __m128d>(black_box([0x401c000000000000; 2]));
        scalar!(
            _mm_mask_add_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x402a000000000000,
            0x4022000000000000
        );
        scalar!(
            _mm_mask_sub_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4014000000000000,
            0x4022000000000000
        );
        scalar!(
            _mm_mask_mul_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4042000000000000,
            0x4022000000000000
        );
        scalar!(
            _mm_mask_div_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4002000000000000,
            0x4022000000000000
        );
        scalar!(
            _mm_mask_min_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4010000000000000,
            0x4022000000000000
        );
        scalar!(
            _mm_mask_max_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4022000000000000,
            0x4022000000000000
        );
        scalar!(
            _mm_mask_sqrt_round_sd::<4>(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4000000000000000,
            0x4022000000000000
        );

        let a_d512 = transmute::<[u64; 8], __m512d>(black_box([0x4022000000000000; 8]));
        let b_d512 = transmute::<[u64; 8], __m512d>(black_box([0x4010000000000000; 8]));
        packed!(
            _mm512_add_round_pd::<4>(a_d512, b_d512),
            __m512d,
            u64,
            8,
            0x402a000000000000
        );
        packed!(
            _mm512_sub_round_pd::<4>(a_d512, b_d512),
            __m512d,
            u64,
            8,
            0x4014000000000000
        );
        packed!(
            _mm512_mul_round_pd::<4>(a_d512, b_d512),
            __m512d,
            u64,
            8,
            0x4042000000000000
        );
        packed!(
            _mm512_div_round_pd::<4>(a_d512, b_d512),
            __m512d,
            u64,
            8,
            0x4002000000000000
        );
        packed!(
            _mm512_min_round_pd::<4>(a_d512, b_d512),
            __m512d,
            u64,
            8,
            0x4010000000000000
        );
        packed!(
            _mm512_max_round_pd::<4>(a_d512, b_d512),
            __m512d,
            u64,
            8,
            0x4022000000000000
        );
        packed!(
            _mm512_sqrt_round_pd::<4>(a_d512),
            __m512d,
            u64,
            8,
            0x4008000000000000
        );

        // Both ordinary scalar GETEXP wrappers select SAE, despite having no
        // "round" in their public names.
        scalar!(
            _mm_mask_getexp_ss(merge_s128, 1, a_s128, b_s128),
            __m128,
            u32,
            4,
            0x40000000,
            0x41100000
        );
        scalar!(
            _mm_mask_getexp_sd(merge_d128, 1, a_d128, b_d128),
            __m128d,
            u64,
            2,
            0x4000000000000000,
            0x4022000000000000
        );
        let one = transmute::<[u32; 4], __m128>(black_box([0x3f800000; 4]));
        let half_ulp = transmute::<[u32; 4], __m128>(black_box([0x33800000; 4]));
        scalar!(
            _mm_mask_add_round_ss::<10>(merge_s128, 1, one, half_ulp),
            __m128,
            u32,
            4,
            0x3f800001,
            0x3f800000
        );
    }
}

fn main() {
    unsafe { check() };
    println!("rounded single and double arithmetic preserved result bits and scalar upper lanes");
}
