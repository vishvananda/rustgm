use std::arch::x86_64::*;
use std::{hint::black_box, mem::transmute};

const F32_LEFT: [u32; 4] = [0x7fc0_1357, 0x8000_0000, 0x40a0_0000, 0xff80_0000];
const F32_RIGHT: [f32; 4] = [1.0, 0.0, 3.0, f32::NEG_INFINITY];
const F64_LEFT: [u64; 2] = [0x7ff8_0000_0000_1357, 0x8000_0000_0000_0000];
const F64_RIGHT: [f64; 2] = [1.0, 0.0];

#[target_feature(enable = "sse2")]
fn sse() {
    unsafe {
        let a = transmute(black_box(F32_LEFT));
        let b = transmute(black_box(F32_RIGHT));
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_cmpeq_ps(a, b)),
            [0, u32::MAX, 0, u32::MAX],
        );
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_cmpunord_ss(a, b)),
            [u32::MAX, 0x8000_0000, 0x40a0_0000, 0xff80_0000],
        );

        let a = transmute(black_box(F64_LEFT));
        let b = transmute(black_box(F64_RIGHT));
        assert_eq!(transmute::<_, [u64; 2]>(_mm_cmpeq_pd(a, b)), [0, u64::MAX],);
        assert_eq!(
            transmute::<_, [u64; 2]>(_mm_cmpunord_sd(a, b)),
            [u64::MAX, 0x8000_0000_0000_0000],
        );
    }
}

#[target_feature(enable = "avx")]
fn avx() {
    unsafe {
        let a = transmute(black_box(F32_LEFT));
        let b = transmute(black_box(F32_RIGHT));
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_cmp_ps::<_CMP_EQ_UQ>(a, b)),
            [u32::MAX, u32::MAX, 0, u32::MAX],
        );
        let a = transmute(black_box(F64_LEFT));
        let b = transmute(black_box(F64_RIGHT));
        assert_eq!(
            transmute::<_, [u64; 2]>(_mm_cmp_sd::<_CMP_EQ_UQ>(a, b)),
            [u64::MAX, 0x8000_0000_0000_0000],
        );

        let a = transmute(black_box([
            F32_LEFT,
            [0x4000_0000, 0x40e0_0000, 0xffc0_2468, 0x4110_0000],
        ]));
        let b = transmute(black_box([F32_RIGHT, [2.0, 5.0, 8.0, 10.0]]));
        let yes = u32::MAX;
        assert_eq!(
            transmute::<_, [u32; 8]>(_mm256_cmp_ps::<_CMP_EQ_UQ>(a, b)),
            [yes, yes, 0, yes, yes, 0, yes, 0],
        );
        let a = transmute(black_box([
            F64_LEFT,
            [0x4014_0000_0000_0000, 0xfff0_0000_0000_0000],
        ]));
        let b = transmute(black_box([F64_RIGHT, [3.0, f64::NEG_INFINITY]]));
        let yes = u64::MAX;
        assert_eq!(
            transmute::<_, [u64; 4]>(_mm256_cmp_pd::<_CMP_ORD_Q>(a, b)),
            [0, yes, yes, yes],
        );
    }
}

fn main() {
    unsafe {
        sse();
        avx();
    }
    println!("8 SSE and AVX floating comparisons");
}
