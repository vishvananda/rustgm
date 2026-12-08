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

#[target_feature(enable = "avx512f,avx512vl")]
fn verify() {
    unsafe {
        let a_s128 = transmute::<[u32; 4], __m128>(black_box([0x40a00000; 4]));
        let b_s128 = transmute::<[u32; 4], __m128>(black_box([0x40800000; 4]));
        let c_s128 = transmute::<[u32; 4], __m128>(black_box([0x40400000; 4]));
        low!(
            _mm_fmadd_round_ss::<4>(a_s128, b_s128, c_s128),
            __m128,
            u32,
            4,
            0x41b80000,
            0x40a00000
        );
        let a_s512 = transmute::<[u32; 16], __m512>(black_box([0x40a00000; 16]));
        let b_s512 = transmute::<[u32; 16], __m512>(black_box([0x40800000; 16]));
        let c_s512 = transmute::<[u32; 16], __m512>(black_box([0x40400000; 16]));
        fused!(
            _mm512_fmadd_round_ps::<4>(a_s512, b_s512, c_s512),
            __m512,
            u32,
            16,
            0x41b80000,
            0x41b80000
        );
        fused!(
            _mm512_fmaddsub_round_ps::<4>(a_s512, b_s512, c_s512),
            __m512,
            u32,
            16,
            0x41880000,
            0x41b80000
        );
        let a_d128 = transmute::<[u64; 2], __m128d>(black_box([0x4014000000000000; 2]));
        let b_d128 = transmute::<[u64; 2], __m128d>(black_box([0x4010000000000000; 2]));
        let c_d128 = transmute::<[u64; 2], __m128d>(black_box([0x4008000000000000; 2]));
        low!(
            _mm_fmadd_round_sd::<4>(a_d128, b_d128, c_d128),
            __m128d,
            u64,
            2,
            0x4037000000000000,
            0x4014000000000000
        );
        let a_d512 = transmute::<[u64; 8], __m512d>(black_box([0x4014000000000000; 8]));
        let b_d512 = transmute::<[u64; 8], __m512d>(black_box([0x4010000000000000; 8]));
        let c_d512 = transmute::<[u64; 8], __m512d>(black_box([0x4008000000000000; 8]));
        fused!(
            _mm512_fmadd_round_pd::<4>(a_d512, b_d512, c_d512),
            __m512d,
            u64,
            8,
            0x4037000000000000,
            0x4037000000000000
        );
        fused!(
            _mm512_fmaddsub_round_pd::<4>(a_d512, b_d512, c_d512),
            __m512d,
            u64,
            8,
            0x4031000000000000,
            0x4037000000000000
        );

        let a = transmute::<[u32; 4], __m128>(black_box([0x3f800001; 4]));
        let b = transmute::<[u32; 4], __m128>(black_box([0x3f7ffffe; 4]));
        let c = transmute::<[u32; 4], __m128>(black_box([0xbf800000; 4]));
        low!(
            _mm_fmadd_round_ss::<8>(a, b, c),
            __m128,
            u32,
            4,
            0xa8800000,
            0x3f800001
        );
    }
}

fn main() {
    unsafe { verify() };
    println!("scalar and packed FMA preserved exact fused and alternating results");
}
