#![feature(simd_x86_clflushopt)]

use std::{
    arch::x86_64::{_mm_clflushopt, _mm_sfence},
    hint::black_box,
};

fn main() {
    #[repr(align(64))]
    struct Lines([u8; 128]);

    let mut lines = Lines([13; 128]);
    lines.0[62] = 29;
    lines.0[65] = 47;
    unsafe {
        _mm_clflushopt(black_box(&lines.0[62]));
        _mm_clflushopt(black_box(&lines.0[65]));
        _mm_sfence();
    }
    let lines = black_box(lines.0);
    assert_eq!((lines[61], lines[62], lines[63]), (13, 29, 13));
    assert_eq!((lines[64], lines[65], lines[66]), (13, 47, 13));
    println!("CLFLUSHOPT preserved the bytes on both cache lines");
}
