use std::arch::x86_64::*;
use std::{hint::black_box, mem::transmute};

const MASK: [u8; 16] = [
    0x7f, 0x82, 0x11, 0x23, 0, 5, 4, 7, 6, 9, 8, 12, 13, 10, 0xff, 0x70,
];

#[target_feature(enable = "ssse3")]
fn shuffle_bytes_128() {
    unsafe {
        let source = transmute(black_box([
            1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
        ]));
        let masks = transmute(black_box(MASK));
        assert_eq!(
            transmute::<_, [u8; 16]>(_mm_shuffle_epi8(source, masks)),
            [16, 0, 2, 4, 1, 6, 5, 8, 7, 10, 9, 13, 14, 11, 0, 1],
        );
    }
}

#[target_feature(enable = "avx2")]
fn shuffle_bytes_256() {
    unsafe {
        let source = transmute(black_box([
            1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 31, 32, 33, 34, 35, 36, 37,
            38, 39, 40, 41, 42, 43, 44, 45, 46,
        ]));
        let masks = transmute(black_box([MASK; 2]));
        assert_eq!(
            transmute::<_, [u8; 32]>(_mm256_shuffle_epi8(source, masks)),
            [
                16, 0, 2, 4, 1, 6, 5, 8, 7, 10, 9, 13, 14, 11, 0, 1, 46, 0, 32, 34, 31, 36, 35, 38,
                37, 40, 39, 43, 44, 41, 0, 31,
            ],
        );
    }
}

#[target_feature(enable = "avx2")]
fn permute_words() {
    unsafe {
        let indices = transmute(black_box([7i32, -8, 17, -1, 5, 26, 12, -5]));
        let integers = transmute(black_box([10u32, 20, 30, 40, 50, 60, 70, 80]));
        assert_eq!(
            transmute::<_, [u32; 8]>(_mm256_permutevar8x32_epi32(integers, indices)),
            [80, 10, 20, 80, 60, 30, 50, 40],
        );

        let floats = transmute(black_box([
            0x8000_0000u32,
            0x7fc0_1234,
            0x7f80_0000,
            0xff80_0000,
            0x0000_0001,
            0x0000_0000,
            0x3f80_0000,
            0xffc0_4321,
        ]));
        assert_eq!(
            transmute::<_, [u32; 8]>(_mm256_permutevar8x32_ps(floats, indices)),
            [
                0xffc0_4321,
                0x8000_0000,
                0x7fc0_1234,
                0xffc0_4321,
                0x0000_0000,
                0x7f80_0000,
                0x0000_0001,
                0xff80_0000,
            ],
        );
    }
}

fn main() {
    unsafe {
        shuffle_bytes_128();
        shuffle_bytes_256();
        permute_words();
    }
    println!("4 packed shuffles");
}
