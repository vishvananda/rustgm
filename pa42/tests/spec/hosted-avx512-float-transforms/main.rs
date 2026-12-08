use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! verify {
    ($op:expr, $vector:ty, $lane:ty, $lanes:literal, $scalar:literal, $answer:expr, $merge:expr, $upper:expr, $ulp:literal) => {{
        let output = transmute::<$vector, [$lane; $lanes]>($op);
        for index in 0..$lanes {
            if $scalar && index != 0 {
                assert_eq!(output[index], $upper);
            } else if index % 2 == 0 {
                assert!(output[index].abs_diff($answer) <= $ulp);
            } else {
                assert_eq!(output[index], $merge);
            }
        }
    }};
}

#[target_feature(enable = "avx512f,avx512dq,avx512vl")]
fn verify_transforms() {
    unsafe {
        let a_ps128 = transmute::<[u32; 4], __m128>(black_box([0x40c80000; 4]));
        let b_ps128 = transmute::<[u32; 4], __m128>(black_box([0x40000000; 4]));
        let approx_ps128 = transmute::<[u32; 4], __m128>(black_box([0x40800000; 4]));
        let merge_ps128 = transmute::<[u32; 4], __m128>(black_box([0x41100000; 4]));
        verify!(
            _mm_mask_getexp_ps(merge_ps128, 0x55, a_ps128),
            __m128,
            u32,
            4,
            false,
            0x40000000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_getmant_ps::<0, 0>(merge_ps128, 0x55, a_ps128),
            __m128,
            u32,
            4,
            false,
            0x3fc80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_roundscale_ps::<0>(merge_ps128, 0x55, a_ps128),
            __m128,
            u32,
            4,
            false,
            0x40c00000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_reduce_ps::<0>(merge_ps128, 0x55, a_ps128),
            __m128,
            u32,
            4,
            false,
            0x3e800000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_scalef_ps(merge_ps128, 0x55, a_ps128, b_ps128),
            __m128,
            u32,
            4,
            false,
            0x41c80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_rcp14_ps(merge_ps128, 0x55, approx_ps128),
            __m128,
            u32,
            4,
            false,
            0x3e800000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm_mask_rsqrt14_ps(merge_ps128, 0x55, approx_ps128),
            __m128,
            u32,
            4,
            false,
            0x3f000000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm_mask_range_ps::<1>(merge_ps128, 0x55, a_ps128, b_ps128),
            __m128,
            u32,
            4,
            false,
            0x40c80000,
            0x41100000,
            0x40c80000,
            0
        );

        let a_ss128 = transmute::<[u32; 4], __m128>(black_box([0x40c80000; 4]));
        let b_ss128 = transmute::<[u32; 4], __m128>(black_box([0x40000000; 4]));
        let approx_ss128 = transmute::<[u32; 4], __m128>(black_box([0x40800000; 4]));
        let merge_ss128 = transmute::<[u32; 4], __m128>(black_box([0x41100000; 4]));
        verify!(
            _mm_mask_getexp_ss(merge_ss128, 1, a_ss128, a_ss128),
            __m128,
            u32,
            4,
            true,
            0x40000000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_getmant_ss::<0, 0>(merge_ss128, 1, a_ss128, a_ss128),
            __m128,
            u32,
            4,
            true,
            0x3fc80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_roundscale_ss::<0>(merge_ss128, 1, a_ss128, a_ss128),
            __m128,
            u32,
            4,
            true,
            0x40c00000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_reduce_ss::<0>(merge_ss128, 1, a_ss128, a_ss128),
            __m128,
            u32,
            4,
            true,
            0x3e800000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_scalef_ss(merge_ss128, 1, a_ss128, b_ss128),
            __m128,
            u32,
            4,
            true,
            0x41c80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm_mask_rcp14_ss(merge_ss128, 1, a_ss128, approx_ss128),
            __m128,
            u32,
            4,
            true,
            0x3e800000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm_mask_rsqrt14_ss(merge_ss128, 1, a_ss128, approx_ss128),
            __m128,
            u32,
            4,
            true,
            0x3f000000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm_mask_range_ss::<1>(merge_ss128, 1, a_ss128, b_ss128),
            __m128,
            u32,
            4,
            true,
            0x40c80000,
            0x41100000,
            0x40c80000,
            0
        );

        let a_ps256 = transmute::<[u32; 8], __m256>(black_box([0x40c80000; 8]));
        let b_ps256 = transmute::<[u32; 8], __m256>(black_box([0x40000000; 8]));
        let approx_ps256 = transmute::<[u32; 8], __m256>(black_box([0x40800000; 8]));
        let merge_ps256 = transmute::<[u32; 8], __m256>(black_box([0x41100000; 8]));
        verify!(
            _mm256_mask_getexp_ps(merge_ps256, 0x55, a_ps256),
            __m256,
            u32,
            8,
            false,
            0x40000000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm256_mask_getmant_ps::<0, 0>(merge_ps256, 0x55, a_ps256),
            __m256,
            u32,
            8,
            false,
            0x3fc80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm256_mask_roundscale_ps::<0>(merge_ps256, 0x55, a_ps256),
            __m256,
            u32,
            8,
            false,
            0x40c00000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm256_mask_reduce_ps::<0>(merge_ps256, 0x55, a_ps256),
            __m256,
            u32,
            8,
            false,
            0x3e800000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm256_mask_scalef_ps(merge_ps256, 0x55, a_ps256, b_ps256),
            __m256,
            u32,
            8,
            false,
            0x41c80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm256_mask_rcp14_ps(merge_ps256, 0x55, approx_ps256),
            __m256,
            u32,
            8,
            false,
            0x3e800000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm256_mask_rsqrt14_ps(merge_ps256, 0x55, approx_ps256),
            __m256,
            u32,
            8,
            false,
            0x3f000000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm256_mask_range_ps::<1>(merge_ps256, 0x55, a_ps256, b_ps256),
            __m256,
            u32,
            8,
            false,
            0x40c80000,
            0x41100000,
            0x40c80000,
            0
        );

        let a_ps512 = transmute::<[u32; 16], __m512>(black_box([0x40c80000; 16]));
        let b_ps512 = transmute::<[u32; 16], __m512>(black_box([0x40000000; 16]));
        let approx_ps512 = transmute::<[u32; 16], __m512>(black_box([0x40800000; 16]));
        let merge_ps512 = transmute::<[u32; 16], __m512>(black_box([0x41100000; 16]));
        verify!(
            _mm512_mask_getexp_ps(merge_ps512, 0x5555, a_ps512),
            __m512,
            u32,
            16,
            false,
            0x40000000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm512_mask_getmant_ps::<0, 0>(merge_ps512, 0x5555, a_ps512),
            __m512,
            u32,
            16,
            false,
            0x3fc80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm512_mask_roundscale_ps::<0>(merge_ps512, 0x5555, a_ps512),
            __m512,
            u32,
            16,
            false,
            0x40c00000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm512_mask_reduce_ps::<0>(merge_ps512, 0x5555, a_ps512),
            __m512,
            u32,
            16,
            false,
            0x3e800000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm512_mask_scalef_ps(merge_ps512, 0x5555, a_ps512, b_ps512),
            __m512,
            u32,
            16,
            false,
            0x41c80000,
            0x41100000,
            0x40c80000,
            0
        );
        verify!(
            _mm512_mask_rcp14_ps(merge_ps512, 0x5555, approx_ps512),
            __m512,
            u32,
            16,
            false,
            0x3e800000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm512_mask_rsqrt14_ps(merge_ps512, 0x5555, approx_ps512),
            __m512,
            u32,
            16,
            false,
            0x3f000000,
            0x41100000,
            0x40c80000,
            1024
        );
        verify!(
            _mm512_mask_range_ps::<1>(merge_ps512, 0x5555, a_ps512, b_ps512),
            __m512,
            u32,
            16,
            false,
            0x40c80000,
            0x41100000,
            0x40c80000,
            0
        );

        let a_pd128 = transmute::<[u64; 2], __m128d>(black_box([0x4019000000000000; 2]));
        let b_pd128 = transmute::<[u64; 2], __m128d>(black_box([0x4000000000000000; 2]));
        let approx_pd128 = transmute::<[u64; 2], __m128d>(black_box([0x4010000000000000; 2]));
        let merge_pd128 = transmute::<[u64; 2], __m128d>(black_box([0x4022000000000000; 2]));
        verify!(
            _mm_mask_getexp_pd(merge_pd128, 0x55, a_pd128),
            __m128d,
            u64,
            2,
            false,
            0x4000000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_getmant_pd::<0, 0>(merge_pd128, 0x55, a_pd128),
            __m128d,
            u64,
            2,
            false,
            0x3ff9000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_roundscale_pd::<0>(merge_pd128, 0x55, a_pd128),
            __m128d,
            u64,
            2,
            false,
            0x4018000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_reduce_pd::<0>(merge_pd128, 0x55, a_pd128),
            __m128d,
            u64,
            2,
            false,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_scalef_pd(merge_pd128, 0x55, a_pd128, b_pd128),
            __m128d,
            u64,
            2,
            false,
            0x4039000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_rcp14_pd(merge_pd128, 0x55, approx_pd128),
            __m128d,
            u64,
            2,
            false,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm_mask_rsqrt14_pd(merge_pd128, 0x55, approx_pd128),
            __m128d,
            u64,
            2,
            false,
            0x3fe0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm_mask_range_pd::<1>(merge_pd128, 0x55, a_pd128, b_pd128),
            __m128d,
            u64,
            2,
            false,
            0x4019000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );

        let a_sd128 = transmute::<[u64; 2], __m128d>(black_box([0x4019000000000000; 2]));
        let b_sd128 = transmute::<[u64; 2], __m128d>(black_box([0x4000000000000000; 2]));
        let approx_sd128 = transmute::<[u64; 2], __m128d>(black_box([0x4010000000000000; 2]));
        let merge_sd128 = transmute::<[u64; 2], __m128d>(black_box([0x4022000000000000; 2]));
        verify!(
            _mm_mask_getexp_sd(merge_sd128, 1, a_sd128, a_sd128),
            __m128d,
            u64,
            2,
            true,
            0x4000000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_getmant_sd::<0, 0>(merge_sd128, 1, a_sd128, a_sd128),
            __m128d,
            u64,
            2,
            true,
            0x3ff9000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_roundscale_sd::<0>(merge_sd128, 1, a_sd128, a_sd128),
            __m128d,
            u64,
            2,
            true,
            0x4018000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_reduce_sd::<0>(merge_sd128, 1, a_sd128, a_sd128),
            __m128d,
            u64,
            2,
            true,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_scalef_sd(merge_sd128, 1, a_sd128, b_sd128),
            __m128d,
            u64,
            2,
            true,
            0x4039000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm_mask_rcp14_sd(merge_sd128, 1, a_sd128, approx_sd128),
            __m128d,
            u64,
            2,
            true,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm_mask_rsqrt14_sd(merge_sd128, 1, a_sd128, approx_sd128),
            __m128d,
            u64,
            2,
            true,
            0x3fe0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm_mask_range_sd::<1>(merge_sd128, 1, a_sd128, b_sd128),
            __m128d,
            u64,
            2,
            true,
            0x4019000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );

        let a_pd256 = transmute::<[u64; 4], __m256d>(black_box([0x4019000000000000; 4]));
        let b_pd256 = transmute::<[u64; 4], __m256d>(black_box([0x4000000000000000; 4]));
        let approx_pd256 = transmute::<[u64; 4], __m256d>(black_box([0x4010000000000000; 4]));
        let merge_pd256 = transmute::<[u64; 4], __m256d>(black_box([0x4022000000000000; 4]));
        verify!(
            _mm256_mask_getexp_pd(merge_pd256, 0x55, a_pd256),
            __m256d,
            u64,
            4,
            false,
            0x4000000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm256_mask_getmant_pd::<0, 0>(merge_pd256, 0x55, a_pd256),
            __m256d,
            u64,
            4,
            false,
            0x3ff9000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm256_mask_roundscale_pd::<0>(merge_pd256, 0x55, a_pd256),
            __m256d,
            u64,
            4,
            false,
            0x4018000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm256_mask_reduce_pd::<0>(merge_pd256, 0x55, a_pd256),
            __m256d,
            u64,
            4,
            false,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm256_mask_scalef_pd(merge_pd256, 0x55, a_pd256, b_pd256),
            __m256d,
            u64,
            4,
            false,
            0x4039000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm256_mask_rcp14_pd(merge_pd256, 0x55, approx_pd256),
            __m256d,
            u64,
            4,
            false,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm256_mask_rsqrt14_pd(merge_pd256, 0x55, approx_pd256),
            __m256d,
            u64,
            4,
            false,
            0x3fe0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm256_mask_range_pd::<1>(merge_pd256, 0x55, a_pd256, b_pd256),
            __m256d,
            u64,
            4,
            false,
            0x4019000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );

        let a_pd512 = transmute::<[u64; 8], __m512d>(black_box([0x4019000000000000; 8]));
        let b_pd512 = transmute::<[u64; 8], __m512d>(black_box([0x4000000000000000; 8]));
        let approx_pd512 = transmute::<[u64; 8], __m512d>(black_box([0x4010000000000000; 8]));
        let merge_pd512 = transmute::<[u64; 8], __m512d>(black_box([0x4022000000000000; 8]));
        verify!(
            _mm512_mask_getexp_pd(merge_pd512, 0x55, a_pd512),
            __m512d,
            u64,
            8,
            false,
            0x4000000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm512_mask_getmant_pd::<0, 0>(merge_pd512, 0x55, a_pd512),
            __m512d,
            u64,
            8,
            false,
            0x3ff9000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm512_mask_roundscale_pd::<0>(merge_pd512, 0x55, a_pd512),
            __m512d,
            u64,
            8,
            false,
            0x4018000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm512_mask_reduce_pd::<0>(merge_pd512, 0x55, a_pd512),
            __m512d,
            u64,
            8,
            false,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm512_mask_scalef_pd(merge_pd512, 0x55, a_pd512, b_pd512),
            __m512d,
            u64,
            8,
            false,
            0x4039000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );
        verify!(
            _mm512_mask_rcp14_pd(merge_pd512, 0x55, approx_pd512),
            __m512d,
            u64,
            8,
            false,
            0x3fd0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm512_mask_rsqrt14_pd(merge_pd512, 0x55, approx_pd512),
            __m512d,
            u64,
            8,
            false,
            0x3fe0000000000000,
            0x4022000000000000,
            0x4019000000000000,
            549_755_813_888
        );
        verify!(
            _mm512_mask_range_pd::<1>(merge_pd512, 0x55, a_pd512, b_pd512),
            __m512d,
            u64,
            8,
            false,
            0x4019000000000000,
            0x4022000000000000,
            0x4019000000000000,
            0
        );

        let suppressed = _mm_mask_getexp_round_ss::<8>(merge_ss128, 0, a_ss128, b_ss128);
        let lanes = transmute::<__m128, [u32; 4]>(suppressed);
        assert_eq!(lanes, [0x41100000, 0x40c80000, 0x40c80000, 0x40c80000]);
    }
}

fn main() {
    unsafe { verify_transforms() };
    println!("masked single and double transforms preserved selected and upper lanes");
}
