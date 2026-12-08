use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! fused {
    ($call:expr, $register:ty, $lane:ty, $width:literal, $even:expr, $odd:expr) => {{
        let lanes = transmute::<$register, [$lane; $width]>($call);
        for index in 0..$width {
            let expected = if index % 2 == 0 { $even } else { $odd };
            assert_eq!(lanes[index], expected);
        }
    }};
}

macro_rules! low {
    ($call:expr, $register:ty, $lane:ty, $width:literal, $expected:expr, $upper:expr) => {{
        let lanes = transmute::<$register, [$lane; $width]>($call);
        assert_eq!(lanes[0], $expected);
        assert_eq!(lanes[1..], [$upper; $width - 1]);
    }};
}

macro_rules! complex {
    ($call:expr, $register:ty, $width:literal, $scalar:literal, $active:expr, $off:expr, $upper:expr) => {{
        let lanes = transmute::<$register, [u32; $width]>($call);
        assert_eq!(lanes[0], $active);
        if $scalar {
            assert_eq!(lanes[1..], [$upper; $width - 1]);
        } else {
            for index in 1..$width {
                let expected = if index % 2 == 0 { $active } else { $off };
                assert_eq!(lanes[index], expected);
            }
        }
    }};
}

#[target_feature(enable = "avx512f,avx512vl,avx512fp16")]
fn verify() {
    unsafe {
        let a_h128 = transmute::<[u16; 8], __m128h>(black_box([0x4500; 8]));
        let b_h128 = transmute::<[u16; 8], __m128h>(black_box([0x4400; 8]));
        let c_h128 = transmute::<[u16; 8], __m128h>(black_box([0x4200; 8]));
        low!(
            _mm_fmadd_round_sh::<4>(a_h128, b_h128, c_h128),
            __m128h,
            u16,
            8,
            0x4dc0,
            0x4500
        );
        let a_h512 = transmute::<[u16; 32], __m512h>(black_box([0x4500; 32]));
        let b_h512 = transmute::<[u16; 32], __m512h>(black_box([0x4400; 32]));
        let c_h512 = transmute::<[u16; 32], __m512h>(black_box([0x4200; 32]));
        fused!(
            _mm512_fmadd_round_ph::<4>(a_h512, b_h512, c_h512),
            __m512h,
            u16,
            32,
            0x4dc0,
            0x4dc0
        );
        fused!(
            _mm512_fmaddsub_round_ph::<4>(a_h512, b_h512, c_h512),
            __m512h,
            u16,
            32,
            0x4c40,
            0x4dc0
        );
        let a_c128 = transmute::<[u32; 4], __m128h>(black_box([0x40003c00; 4]));
        let b_c128 = transmute::<[u32; 4], __m128h>(black_box([0x44004200; 4]));
        let c_c128 = transmute::<[u32; 4], __m128h>(black_box([0x46004500; 4]));
        complex!(
            _mm_mask_fmul_pch(c_c128, 0x55, a_c128, b_c128),
            __m128h,
            4,
            false,
            0x4900c500,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm_mask_fcmul_pch(c_c128, 0x55, a_c128, b_c128),
            __m128h,
            4,
            false,
            0x40004980,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm_mask3_fmadd_pch(a_c128, b_c128, c_c128, 0x55),
            __m128h,
            4,
            false,
            0x4c000000,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm_mask3_fcmadd_pch(a_c128, b_c128, c_c128, 0x55),
            __m128h,
            4,
            false,
            0x48004c00,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm_maskz_fmadd_pch(0x55, a_c128, b_c128, c_c128),
            __m128h,
            4,
            false,
            0x4c000000,
            0,
            0x40003c00
        );
        complex!(
            _mm_maskz_fcmadd_pch(0x55, a_c128, b_c128, c_c128),
            __m128h,
            4,
            false,
            0x48004c00,
            0,
            0x40003c00
        );
        let a_c256 = transmute::<[u32; 8], __m256h>(black_box([0x40003c00; 8]));
        let b_c256 = transmute::<[u32; 8], __m256h>(black_box([0x44004200; 8]));
        let c_c256 = transmute::<[u32; 8], __m256h>(black_box([0x46004500; 8]));
        complex!(
            _mm256_mask_fmul_pch(c_c256, 0x55, a_c256, b_c256),
            __m256h,
            8,
            false,
            0x4900c500,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm256_mask_fcmul_pch(c_c256, 0x55, a_c256, b_c256),
            __m256h,
            8,
            false,
            0x40004980,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm256_mask3_fmadd_pch(a_c256, b_c256, c_c256, 0x55),
            __m256h,
            8,
            false,
            0x4c000000,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm256_mask3_fcmadd_pch(a_c256, b_c256, c_c256, 0x55),
            __m256h,
            8,
            false,
            0x48004c00,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm256_maskz_fmadd_pch(0x55, a_c256, b_c256, c_c256),
            __m256h,
            8,
            false,
            0x4c000000,
            0,
            0x40003c00
        );
        complex!(
            _mm256_maskz_fcmadd_pch(0x55, a_c256, b_c256, c_c256),
            __m256h,
            8,
            false,
            0x48004c00,
            0,
            0x40003c00
        );
        let a_c512 = transmute::<[u32; 16], __m512h>(black_box([0x40003c00; 16]));
        let b_c512 = transmute::<[u32; 16], __m512h>(black_box([0x44004200; 16]));
        let c_c512 = transmute::<[u32; 16], __m512h>(black_box([0x46004500; 16]));
        complex!(
            _mm512_mask_fmul_pch(c_c512, 0x5555, a_c512, b_c512),
            __m512h,
            16,
            false,
            0x4900c500,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm512_mask_fcmul_pch(c_c512, 0x5555, a_c512, b_c512),
            __m512h,
            16,
            false,
            0x40004980,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm512_mask3_fmadd_pch(a_c512, b_c512, c_c512, 0x5555),
            __m512h,
            16,
            false,
            0x4c000000,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm512_mask3_fcmadd_pch(a_c512, b_c512, c_c512, 0x5555),
            __m512h,
            16,
            false,
            0x48004c00,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm512_maskz_fmadd_pch(0x5555, a_c512, b_c512, c_c512),
            __m512h,
            16,
            false,
            0x4c000000,
            0,
            0x40003c00
        );
        complex!(
            _mm512_maskz_fcmadd_pch(0x5555, a_c512, b_c512, c_c512),
            __m512h,
            16,
            false,
            0x48004c00,
            0,
            0x40003c00
        );
        let a_c128_s = transmute::<[u32; 4], __m128h>(black_box([0x40003c00; 4]));
        let b_c128_s = transmute::<[u32; 4], __m128h>(black_box([0x44004200; 4]));
        let c_c128_s = transmute::<[u32; 4], __m128h>(black_box([0x46004500; 4]));
        complex!(
            _mm_mask_fmul_sch(c_c128_s, 1, a_c128_s, b_c128_s),
            __m128h,
            4,
            true,
            0x4900c500,
            0x46004500,
            0x40003c00
        );
        complex!(
            _mm_mask_fcmul_sch(c_c128_s, 1, a_c128_s, b_c128_s),
            __m128h,
            4,
            true,
            0x40004980,
            0x46004500,
            0x40003c00
        );
        // The original mask3 wrappers explicitly splice the upper lanes from C.
        complex!(
            _mm_mask3_fmadd_sch(a_c128_s, b_c128_s, c_c128_s, 1),
            __m128h,
            4,
            true,
            0x4c000000,
            0x46004500,
            0x46004500
        );
        complex!(
            _mm_mask3_fcmadd_sch(a_c128_s, b_c128_s, c_c128_s, 1),
            __m128h,
            4,
            true,
            0x48004c00,
            0x46004500,
            0x46004500
        );
        complex!(
            _mm_maskz_fmadd_sch(1, a_c128_s, b_c128_s, c_c128_s),
            __m128h,
            4,
            true,
            0x4c000000,
            0,
            0x40003c00
        );
        complex!(
            _mm_maskz_fcmadd_sch(1, a_c128_s, b_c128_s, c_c128_s),
            __m128h,
            4,
            true,
            0x48004c00,
            0,
            0x40003c00
        );

        let disabled = black_box(0);
        complex!(
            _mm_maskz_fmadd_round_sch::<8>(disabled, a_c128_s, b_c128_s, c_c128_s),
            __m128h,
            4,
            true,
            0,
            0,
            0x40003c00
        );
        complex!(
            _mm_mask3_fcmadd_sch(a_c128_s, b_c128_s, c_c128_s, disabled),
            __m128h,
            4,
            true,
            0x46004500,
            0,
            0x46004500
        );
    }
}

fn main() {
    unsafe { verify() };
    println!("packed, scalar and complex half arithmetic preserved exact fused results");
}
