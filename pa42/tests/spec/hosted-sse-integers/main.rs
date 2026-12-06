use std::arch::x86_64::*;
use std::{hint::black_box, mem::transmute};

#[target_feature(enable = "sse2")]
fn sse2() {
    unsafe {
        let a = transmute(black_box([i16::MIN, i16::MIN, 3, -7, 1, 2, 0, 0]));
        let b = transmute(black_box([i16::MIN, i16::MIN, 5, 11, 3, 4, 1, 2]));
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm_madd_epi16(a, b)),
            [i32::MIN, -62, 11, 0],
        );

        let a = transmute(black_box([[255u8; 8], [9; 8]]));
        let b = transmute(black_box([[0u8; 8], [7; 8]]));
        assert_eq!(transmute::<_, [u64; 2]>(_mm_sad_epu8(a, b)), [2040, 16]);
    }
}

macro_rules! check_sign {
    ($lane:ty, $operation:ident, $groups:literal) => {{
        let a = transmute(black_box([[<$lane>::MIN, 19, -23, 11]; $groups]));
        let b = transmute(black_box([[-1 as $lane, 0, 4, -90]; $groups]));
        assert_eq!(
            transmute::<_, [[$lane; 4]; $groups]>($operation(a, b)),
            [[<$lane>::MIN, 0, -23, -11]; $groups],
        );
    }};
}

#[target_feature(enable = "ssse3")]
fn ssse3() {
    unsafe {
        let a = transmute(black_box([[255u8, 255, 255, 255, 2, 3, 0, 4]; 2]));
        let b = transmute(black_box([[127i8, 127, -128, -128, -7, 9, 7, -128]; 2]));
        assert_eq!(
            transmute::<_, [[i16; 4]; 2]>(_mm_maddubs_epi16(a, b)),
            [[i16::MAX, i16::MIN, 13, -512]; 2],
        );

        let a = transmute(black_box([
            i16::MIN,
            i16::MAX,
            16384,
            -16384,
            1,
            -1,
            20000,
            -20000,
        ]));
        let b = transmute(black_box([
            i16::MIN,
            i16::MAX,
            1,
            1,
            16384,
            16384,
            16384,
            16384,
        ]));
        assert_eq!(
            transmute::<_, [i16; 8]>(_mm_mulhrs_epi16(a, b)),
            [i16::MIN, 32766, 1, 0, 1, 0, 10000, -10000],
        );

        check_sign!(i8, _mm_sign_epi8, 4);
        check_sign!(i16, _mm_sign_epi16, 2);
        check_sign!(i32, _mm_sign_epi32, 1);
    }
}

fn main() {
    unsafe {
        sse2();
        ssse3();
    }
    println!("7 SSE2 and SSSE3 integer operations");
}
