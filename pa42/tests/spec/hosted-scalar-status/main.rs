#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! predicates {
    ($a:expr, $b:expr; $($operation:ident),+ $(,)?) => {
        [$($operation($a, $b)),+]
    };
}

#[target_feature(enable = "sse2")]
fn compare_single(a: __m128, b: __m128) -> [i32; 12] {
    predicates!(
        a, b;
        _mm_comieq_ss, _mm_comineq_ss, _mm_comilt_ss, _mm_comile_ss, _mm_comigt_ss, _mm_comige_ss,
        _mm_ucomieq_ss, _mm_ucomineq_ss, _mm_ucomilt_ss, _mm_ucomile_ss, _mm_ucomigt_ss, _mm_ucomige_ss,
    )
}

#[target_feature(enable = "sse2")]
fn compare_double(a: __m128d, b: __m128d) -> [i32; 12] {
    predicates!(
        a, b;
        _mm_comieq_sd, _mm_comineq_sd, _mm_comilt_sd, _mm_comile_sd, _mm_comigt_sd, _mm_comige_sd,
        _mm_ucomieq_sd, _mm_ucomineq_sd, _mm_ucomilt_sd, _mm_ucomile_sd, _mm_ucomigt_sd, _mm_ucomige_sd,
    )
}

fn single(bits: u32) -> __m128 {
    unsafe { transmute::<[u32; 4], __m128>(black_box([bits, 0x7f80_0001, 0x7fc0_02ca, 7])) }
}

fn double(bits: u64) -> __m128d {
    unsafe { transmute::<[u64; 2], __m128d>(black_box([bits, 0x7ff0_0000_0000_0001])) }
}

#[target_feature(enable = "sse2")]
fn check_results() {
    let left32 = single(0xbf80_0000);
    let right32 = single(0x4070_0000);
    let zero32 = single(0);
    let minus_zero32 = single(0x8000_0000);
    let nan32 = single(0x7fc0_002b);
    let left64 = double(0xbff0_0000_0000_0000);
    let right64 = double(0x400e_0000_0000_0000);
    let zero64 = double(0);
    let minus_zero64 = double(0x8000_0000_0000_0000);
    let nan64 = double(0x7ff8_0000_0000_002b);

    let less = [0, 1, 1, 1, 0, 0, 0, 1, 1, 1, 0, 0];
    let greater = [0, 1, 0, 0, 1, 1, 0, 1, 0, 0, 1, 1];
    let equal = [1, 0, 0, 1, 0, 1, 1, 0, 0, 1, 0, 1];
    let unordered = [0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    assert_eq!(compare_single(left32, right32), less);
    assert_eq!(compare_single(right32, left32), greater);
    assert_eq!(compare_single(zero32, minus_zero32), equal);
    assert_eq!(compare_single(nan32, right32), unordered);
    assert_eq!(compare_single(left32, nan32), unordered);
    assert_eq!(compare_double(left64, right64), less);
    assert_eq!(compare_double(right64, left64), greater);
    assert_eq!(compare_double(zero64, minus_zero64), equal);
    assert_eq!(compare_double(nan64, right64), unordered);
    assert_eq!(compare_double(left64, nan64), unordered);
}

#[target_feature(enable = "sse2")]
fn check_mxcsr() {
    let quiet32 = single(0x7fc0_002b);
    let signaling32 = single(0x7f80_002b);
    let quiet64 = double(0x7ff8_0000_0000_002b);
    let signaling64 = double(0x7ff0_0000_0000_002b);
    let number32 = single(0x3f80_0000);
    let number64 = double(0x3ff0_0000_0000_0000);
    unsafe {
        let original = _mm_getcsr();
        let clear = (original | 0x80) & !0x3f;
        _mm_setcsr(clear);
        black_box(_mm_ucomieq_ss(number32, number32));
        black_box(_mm_ucomieq_sd(number64, number64));
        let upper_ignored = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        black_box(_mm_ucomieq_ss(quiet32, number32));
        black_box(_mm_ucomieq_sd(number64, quiet64));
        let quiet = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        black_box(_mm_comieq_ss(quiet32, number32));
        let single_invalid = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        black_box(_mm_comieq_sd(number64, quiet64));
        let double_invalid = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        black_box(_mm_ucomieq_ss(signaling32, number32));
        let single_signaling = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        black_box(_mm_ucomieq_sd(number64, signaling64));
        let double_signaling = _mm_getcsr() & 1;
        _mm_setcsr(original);
        assert_eq!(
            [
                upper_ignored,
                quiet,
                single_invalid,
                double_invalid,
                single_signaling,
                double_signaling
            ],
            [0, 0, 1, 1, 1, 1]
        );
    }
}

fn main() {
    unsafe {
        check_results();
        check_mxcsr();
    }
    println!("24 scalar comparisons preserved predicates and MXCSR");
}
