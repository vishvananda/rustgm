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

#[target_feature(enable = "avx512f,avx512vl,avx512fp16")]
fn verify_transforms() {
    unsafe {
        let a_ph128 = transmute::<[u16; 8], __m128h>(black_box([0x4640; 8]));
        let b_ph128 = transmute::<[u16; 8], __m128h>(black_box([0x4000; 8]));
        let approx_ph128 = transmute::<[u16; 8], __m128h>(black_box([0x4400; 8]));
        let merge_ph128 = transmute::<[u16; 8], __m128h>(black_box([0x4880; 8]));
        verify!(
            _mm_mask_getexp_ph(merge_ph128, 0x55, a_ph128),
            __m128h,
            u16,
            8,
            false,
            0x4000,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_getmant_ph::<0, 0>(merge_ph128, 0x55, a_ph128),
            __m128h,
            u16,
            8,
            false,
            0x3e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_roundscale_ph::<0>(merge_ph128, 0x55, a_ph128),
            __m128h,
            u16,
            8,
            false,
            0x4600,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_reduce_ph::<0>(merge_ph128, 0x55, a_ph128),
            __m128h,
            u16,
            8,
            false,
            0x3400,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_scalef_ph(merge_ph128, 0x55, a_ph128, b_ph128),
            __m128h,
            u16,
            8,
            false,
            0x4e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_rcp_ph(merge_ph128, 0x55, approx_ph128),
            __m128h,
            u16,
            8,
            false,
            0x3400,
            0x4880,
            0x4640,
            2
        );
        verify!(
            _mm_mask_rsqrt_ph(merge_ph128, 0x55, approx_ph128),
            __m128h,
            u16,
            8,
            false,
            0x3800,
            0x4880,
            0x4640,
            2
        );

        let a_sh128 = transmute::<[u16; 8], __m128h>(black_box([0x4640; 8]));
        let b_sh128 = transmute::<[u16; 8], __m128h>(black_box([0x4000; 8]));
        let approx_sh128 = transmute::<[u16; 8], __m128h>(black_box([0x4400; 8]));
        let merge_sh128 = transmute::<[u16; 8], __m128h>(black_box([0x4880; 8]));
        verify!(
            _mm_mask_getexp_sh(merge_sh128, 1, a_sh128, a_sh128),
            __m128h,
            u16,
            8,
            true,
            0x4000,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_getmant_sh::<0, 0>(merge_sh128, 1, a_sh128, a_sh128),
            __m128h,
            u16,
            8,
            true,
            0x3e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_roundscale_sh::<0>(merge_sh128, 1, a_sh128, a_sh128),
            __m128h,
            u16,
            8,
            true,
            0x4600,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_reduce_sh::<0>(merge_sh128, 1, a_sh128, a_sh128),
            __m128h,
            u16,
            8,
            true,
            0x3400,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_scalef_sh(merge_sh128, 1, a_sh128, b_sh128),
            __m128h,
            u16,
            8,
            true,
            0x4e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm_mask_rcp_sh(merge_sh128, 1, a_sh128, approx_sh128),
            __m128h,
            u16,
            8,
            true,
            0x3400,
            0x4880,
            0x4640,
            2
        );
        verify!(
            _mm_mask_rsqrt_sh(merge_sh128, 1, a_sh128, approx_sh128),
            __m128h,
            u16,
            8,
            true,
            0x3800,
            0x4880,
            0x4640,
            2
        );

        let a_ph256 = transmute::<[u16; 16], __m256h>(black_box([0x4640; 16]));
        let b_ph256 = transmute::<[u16; 16], __m256h>(black_box([0x4000; 16]));
        let approx_ph256 = transmute::<[u16; 16], __m256h>(black_box([0x4400; 16]));
        let merge_ph256 = transmute::<[u16; 16], __m256h>(black_box([0x4880; 16]));
        verify!(
            _mm256_mask_getexp_ph(merge_ph256, 0x5555, a_ph256),
            __m256h,
            u16,
            16,
            false,
            0x4000,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm256_mask_getmant_ph::<0, 0>(merge_ph256, 0x5555, a_ph256),
            __m256h,
            u16,
            16,
            false,
            0x3e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm256_mask_roundscale_ph::<0>(merge_ph256, 0x5555, a_ph256),
            __m256h,
            u16,
            16,
            false,
            0x4600,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm256_mask_reduce_ph::<0>(merge_ph256, 0x5555, a_ph256),
            __m256h,
            u16,
            16,
            false,
            0x3400,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm256_mask_scalef_ph(merge_ph256, 0x5555, a_ph256, b_ph256),
            __m256h,
            u16,
            16,
            false,
            0x4e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm256_mask_rcp_ph(merge_ph256, 0x5555, approx_ph256),
            __m256h,
            u16,
            16,
            false,
            0x3400,
            0x4880,
            0x4640,
            2
        );
        verify!(
            _mm256_mask_rsqrt_ph(merge_ph256, 0x5555, approx_ph256),
            __m256h,
            u16,
            16,
            false,
            0x3800,
            0x4880,
            0x4640,
            2
        );

        let a_ph512 = transmute::<[u16; 32], __m512h>(black_box([0x4640; 32]));
        let b_ph512 = transmute::<[u16; 32], __m512h>(black_box([0x4000; 32]));
        let approx_ph512 = transmute::<[u16; 32], __m512h>(black_box([0x4400; 32]));
        let merge_ph512 = transmute::<[u16; 32], __m512h>(black_box([0x4880; 32]));
        verify!(
            _mm512_mask_getexp_ph(merge_ph512, 0x5555_5555, a_ph512),
            __m512h,
            u16,
            32,
            false,
            0x4000,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm512_mask_getmant_ph::<0, 0>(merge_ph512, 0x5555_5555, a_ph512),
            __m512h,
            u16,
            32,
            false,
            0x3e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm512_mask_roundscale_ph::<0>(merge_ph512, 0x5555_5555, a_ph512),
            __m512h,
            u16,
            32,
            false,
            0x4600,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm512_mask_reduce_ph::<0>(merge_ph512, 0x5555_5555, a_ph512),
            __m512h,
            u16,
            32,
            false,
            0x3400,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm512_mask_scalef_ph(merge_ph512, 0x5555_5555, a_ph512, b_ph512),
            __m512h,
            u16,
            32,
            false,
            0x4e40,
            0x4880,
            0x4640,
            0
        );
        verify!(
            _mm512_mask_rcp_ph(merge_ph512, 0x5555_5555, approx_ph512),
            __m512h,
            u16,
            32,
            false,
            0x3400,
            0x4880,
            0x4640,
            2
        );
        verify!(
            _mm512_mask_rsqrt_ph(merge_ph512, 0x5555_5555, approx_ph512),
            __m512h,
            u16,
            32,
            false,
            0x3800,
            0x4880,
            0x4640,
            2
        );

        let negative = transmute::<[u16; 8], __m128h>(black_box([0xc640; 8]));
        let mantissa = _mm_mask_getmant_ph::<2, 1>(merge_ph128, 1, negative);
        let lanes = transmute::<__m128h, [u16; 8]>(mantissa);
        assert_eq!([lanes[0], lanes[1]], [0x3a40, 0x4880]);

        let large = transmute::<[u16; 32], __m512h>(black_box([0x7bff; 32]));
        let rounded = _mm512_mask_scalef_round_ph::<9>(merge_ph512, 1, large, b_ph512);
        let lanes = transmute::<__m512h, [u16; 32]>(rounded);
        assert_eq!([lanes[0], lanes[1]], [0x7bff, 0x4880]);
    }
}

fn main() {
    unsafe { verify_transforms() };
    println!("masked half transforms preserved selected and upper lanes");
}
