#![feature(stdarch_x86_avx512vp2intersect)]

use std::arch::x86_64::*;
use std::mem::transmute;

#[target_feature(enable = "avx512vp2intersect,avx512vl")]
fn verify() -> (u16, u16) {
    unsafe {
        let (mut left, mut right) = (0xfeu8, 0x7fu8);
        _mm_2intersect_epi32(
            transmute([10i32, 20, 20, 40]),
            transmute([99i32, 20, 40, 77]),
            &mut left,
            &mut right,
        );
        assert_eq!((left, right), (14, 6));
        _mm_2intersect_epi64(
            transmute([-17i64, 660]),
            transmute([660i64, 41]),
            &mut left,
            &mut right,
        );
        assert_eq!((left, right), (2, 1));

        _mm256_2intersect_epi32(
            transmute([10i32, 20, 20, 40, 1, 2, 3, 101]),
            transmute([99i32, 20, 40, 77, 101, 66, 88, 90]),
            &mut left,
            &mut right,
        );
        assert_eq!((left, right), (142, 22));
        _mm256_2intersect_epi64(
            transmute([1i64, 2, 3, 4]),
            transmute([5i64, 4, 6, 3]),
            &mut left,
            &mut right,
        );
        assert_eq!((left, right), (12, 10));

        let mut a = [77i64; 8];
        let mut b = [-20i64; 8];
        a[7] = 41;
        b[6] = 41;
        _mm512_2intersect_epi64(transmute(a), transmute(b), &mut left, &mut right);
        assert_eq!((left, right), (128, 64));

        let (mut left, mut right) = (0xffffu16, 0x7fffu16);
        let mut a = [77i32; 16];
        let mut b = [-20i32; 16];
        a[15] = 41;
        b[13] = 41;
        _mm512_2intersect_epi32(transmute(a), transmute(b), &mut left, &mut right);
        (left, right)
    }
}

fn main() {
    let (left, right) = unsafe { verify() };
    println!("{left} {right}");
}
