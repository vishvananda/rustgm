use std::arch::x86_64::*;
use std::{hint::black_box, mem::transmute};

const A: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const B: [u8; 16] = [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19];

#[target_feature(enable = "sse4.1")]
fn sse41() {
    unsafe {
        let a = transmute(black_box(A));
        let b = transmute(black_box(B));
        assert_eq!(
            transmute::<_, [u16; 8]>(_mm_mpsadbw_epu8::<0>(a, b)),
            [16, 12, 8, 4, 0, 4, 8, 12],
        );
        assert_eq!(
            transmute::<_, [u16; 8]>(_mm_mpsadbw_epu8::<7>(a, b)),
            [48, 44, 40, 36, 32, 28, 24, 20],
        );
    }
}

#[target_feature(enable = "avx2")]
fn avx2() {
    let a_high = [
        90u8, 92, 94, 96, 98, 100, 102, 104, 106, 108, 110, 112, 114, 116, 118, 120,
    ];
    let b_high = [
        110u8, 109, 108, 107, 106, 105, 104, 103, 102, 101, 100, 99, 98, 97, 96, 95,
    ];
    unsafe {
        let a = transmute(black_box([A, a_high]));
        let b = transmute(black_box([B, b_high]));
        let expected = [
            [64, 60, 56, 52, 48, 44, 40, 36],
            [16, 12, 12, 14, 18, 26, 34, 42],
        ];
        assert_eq!(
            transmute::<_, [[u16; 8]; 2]>(_mm256_mpsadbw_epu8::<0x2b>(a, b)),
            expected,
        );
        assert_eq!(
            transmute::<_, [[u16; 8]; 2]>(_mm256_mpsadbw_epu8::<0xeb>(a, b)),
            expected,
        );

        let full = transmute(black_box([255u8; 32]));
        let zero = transmute(black_box([0u8; 32]));
        assert_eq!(
            transmute::<_, [u16; 16]>(_mm256_mpsadbw_epu8::<63>(full, zero)),
            [1020; 16],
        );
    }
}

fn main() {
    unsafe {
        sse41();
        avx2();
    }
    println!("5 sliding SAD observations");
}
