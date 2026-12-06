#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

#[target_feature(enable = "avx")]
fn check() {
    const MIN: i32 = i32::MIN;
    unsafe {
        let saved = _mm_getcsr();
        let nearest = (saved & !0x603f) | 0x1f80;
        _mm_setcsr(nearest);
        let single = [
            1.75f32,
            -1.75,
            f32::NAN,
            2147483648.0,
            2.5,
            -2.5,
            5.25,
            -5.25,
        ];
        let doubles = [1.75f64, -1.75, f64::NAN, 2147483648.0];
        let single_low = transmute(black_box([single[0], single[1], single[2], single[3]]));
        let double_low = transmute(black_box([doubles[0], doubles[1]]));
        let single = transmute(black_box(single));
        let doubles = transmute(black_box(doubles));

        assert_eq!(
            transmute::<_, [i32; 4]>(_mm_cvtps_epi32(single_low)),
            [2, -2, MIN, MIN],
        );
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm_cvttps_epi32(single_low)),
            [1, -1, MIN, MIN],
        );
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm_cvtpd_epi32(double_low)),
            [2, -2, 0, 0],
        );
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm_cvttpd_epi32(double_low)),
            [1, -1, 0, 0],
        );
        assert_eq!(
            transmute::<_, [i32; 8]>(_mm256_cvtps_epi32(single)),
            [2, -2, MIN, MIN, 2, -2, 5, -5],
        );
        assert_eq!(
            transmute::<_, [i32; 8]>(_mm256_cvttps_epi32(single)),
            [1, -1, MIN, MIN, 2, -2, 5, -5],
        );
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm256_cvtpd_epi32(doubles)),
            [2, -2, MIN, MIN],
        );
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm256_cvttpd_epi32(doubles)),
            [1, -1, MIN, MIN],
        );
        assert_eq!(_mm_getcsr() & 1, 1);

        _mm_setcsr(nearest | 0x2000);
        let fractional = transmute(black_box([1.75f64, -1.75, 2.5, -2.5]));
        assert_eq!(
            transmute::<_, [i32; 4]>(_mm256_cvtpd_epi32(fractional)),
            [1, -2, 2, -3],
        );
        assert_eq!(_mm_getcsr() & 0x21, 0x20);
        _mm_setcsr(saved);
    }
}

fn main() {
    unsafe { check() };
    println!("8 packed conversions and MXCSR effects");
}
