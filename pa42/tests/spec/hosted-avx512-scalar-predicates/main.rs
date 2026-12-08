#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! verify {
    ($op:ident, $number:expr, $minus_zero:expr, $zero:expr, $nan:expr) => {{
        let number = $number;
        let minus_zero = $minus_zero;
        let zero = $zero;
        let nan = $nan;
        let original = _mm_getcsr();
        let clear = (original | 0x80) & !0x3f;
        _mm_setcsr(clear);
        let equal = black_box($op::<_CMP_EQ_OQ, 4>(minus_zero, zero));
        let less = black_box($op::<_CMP_LT_OQ, 4>(minus_zero, number));
        let unordered = black_box($op::<_CMP_UNORD_Q, 4>(nan, number));
        let above_fifteen = black_box($op::<_CMP_NEQ_OS, 8>(minus_zero, number));
        let quiet = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        let signal = black_box($op::<_CMP_EQ_OS, 4>(nan, number));
        let reports = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        let suppressed = black_box($op::<_CMP_EQ_OS, 8>(nan, number));
        let hides = _mm_getcsr() & 1;
        _mm_setcsr(original);
        assert_eq!(
            [equal, less, unordered, above_fifteen, signal, suppressed],
            [1, 1, 1, 1, 0, 0]
        );
        assert_eq!([quiet, reports, hides], [0, 1, 0]);
    }};
}

fn single(bits: u32) -> __m128 {
    let mut words = [0x7f80_0001; 4];
    words[0] = bits;
    unsafe { transmute::<[u32; 4], __m128>(black_box(words)) }
}

fn double(bits: u64) -> __m128d {
    let mut words = [0x7ff0_0000_0000_0001; 2];
    words[0] = bits;
    unsafe { transmute::<[u64; 2], __m128d>(black_box(words)) }
}

#[target_feature(enable = "avx512f")]
fn verify_native() {
    unsafe {
        verify!(
            _mm_comi_round_ss,
            single(0x3f80_0000),
            single(0x8000_0000),
            single(0),
            single(0x7fc0_0042)
        );
        verify!(
            _mm_comi_round_sd,
            double(0x3ff0_0000_0000_0000),
            double(0x8000_0000_0000_0000),
            double(0),
            double(0x7ff8_0000_0000_0042)
        );
    }
}

fn main() {
    unsafe { verify_native() };
    println!("single and double scalar predicates preserve MXCSR and SAE");
}
