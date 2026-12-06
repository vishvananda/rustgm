use std::arch::x86_64::*;
use std::{hint::black_box, mem::transmute};

#[target_feature(enable = "avx2")]
fn multiply() {
    unsafe {
        let left = transmute(black_box([[i16::MIN, i16::MIN, 3, -7, 1, 2, 0, 0]; 2]));
        let right = transmute(black_box([[i16::MIN, i16::MIN, 5, 11, 3, 4, 1, 2]; 2]));
        assert_eq!(
            transmute::<_, [[i32; 4]; 2]>(_mm256_madd_epi16(left, right)),
            [[i32::MIN, -62, 11, 0]; 2],
        );

        let unsigned = transmute(black_box([[255u8, 255, 255, 255, 2, 3, 0, 4]; 4]));
        let signed = transmute(black_box([[127i8, 127, -128, -128, -7, 9, 7, -128]; 4]));
        assert_eq!(
            transmute::<_, [[i16; 4]; 4]>(_mm256_maddubs_epi16(unsigned, signed)),
            [[i16::MAX, i16::MIN, 13, -512]; 4],
        );

        let left = transmute(black_box(
            [[i16::MIN, i16::MAX, 16384, -16384, 1, -1, 20000, -20000]; 2],
        ));
        let right = transmute(black_box(
            [[i16::MIN, i16::MAX, 1, 1, 16384, 16384, 16384, 16384]; 2],
        ));
        assert_eq!(
            transmute::<_, [[i16; 8]; 2]>(_mm256_mulhrs_epi16(left, right)),
            [[i16::MIN, 32766, 1, 0, 1, 0, 10000, -10000]; 2],
        );
    }
}

#[target_feature(enable = "avx2")]
fn differences() {
    unsafe {
        let left = transmute(black_box([[255u8; 8], [7; 8], [100; 8], [0; 8]]));
        let right = transmute(black_box([[0u8; 8], [9; 8], [90; 8], [3; 8]]));
        assert_eq!(
            transmute::<_, [u64; 4]>(_mm256_sad_epu8(left, right)),
            [2040, 16, 80, 24],
        );
    }
}

macro_rules! check_sign {
    ($lane:ty, $operation:ident, $groups:literal) => {{
        let left = transmute(black_box([[<$lane>::MIN, 19, -23, 11]; $groups]));
        let right = transmute(black_box([[-1 as $lane, 0, 4, -90]; $groups]));
        assert_eq!(
            transmute::<_, [[$lane; 4]; $groups]>($operation(left, right)),
            [[<$lane>::MIN, 0, -23, -11]; $groups],
        );
    }};
}

#[target_feature(enable = "avx2")]
fn signs() {
    unsafe {
        check_sign!(i8, _mm256_sign_epi8, 8);
        check_sign!(i16, _mm256_sign_epi16, 4);
        check_sign!(i32, _mm256_sign_epi32, 2);
    }
}

fn main() {
    unsafe {
        multiply();
        differences();
        signs();
    }
    println!("7 AVX2 integer operations");
}
