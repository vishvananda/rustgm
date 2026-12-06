#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

#[target_feature(enable = "sse2")]
fn check() {
    unsafe {
        let saved = _mm_getcsr();
        let nearest = (saved & !0x603f) | 0x1f80;
        _mm_setcsr(nearest);
        let single = transmute(black_box([-1.75_f32, f32::NAN, 19., 20.]));
        let double = transmute(black_box([3.75_f64, f64::NAN]));
        assert_eq!(_mm_cvtss_si32(single), -2);
        assert_eq!(_mm_cvttss_si32(single), -1);
        assert_eq!(_mm_cvtsd_si32(double), 4);
        assert_eq!(_mm_cvttsd_si32(double), 3);
        assert_eq!(_mm_getcsr() & 0x21, 0x20);

        let wide_single = transmute(black_box([4294967296.0_f32, f32::NAN, 3., 4.]));
        let wide_double = transmute(black_box([-4294967296.75_f64, f64::NAN]));
        assert_eq!(_mm_cvtss_si64(wide_single), 4294967296);
        assert_eq!(_mm_cvttss_si64(wide_single), 4294967296);
        assert_eq!(_mm_cvtsd_si64(wide_double), -4294967297);
        assert_eq!(_mm_cvttsd_si64(wide_double), -4294967296);

        let out_of_range = transmute(black_box([2147483648.0_f32, 0., 0., 0.]));
        let nan = transmute(black_box([f64::NAN, 0.]));
        assert_eq!(_mm_cvtss_si32(out_of_range), i32::MIN);
        assert_eq!(_mm_cvttsd_si64(nan), i64::MIN);
        assert_eq!(_mm_getcsr() & 1, 1);

        _mm_setcsr(nearest | 0x4000);
        let preserved = transmute(black_box([0u32, 0x8000_0000, 0x7f80_1234, 0xffc0_5678]));
        let halfway = transmute(black_box([
            0x3ff0_0000_1000_0000_u64,
            0x7ff0_0000_0000_0001,
        ]));
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_cvtsd_ss(preserved, halfway)),
            [0x3f80_0001, 0x8000_0000, 0x7f80_1234, 0xffc0_5678],
        );
        assert_eq!(_mm_getcsr() & 0x21, 0x20);
        _mm_setcsr(saved);
    }
}

fn main() {
    unsafe { check() };
    println!("9 scalar conversions preserved MXCSR and upper lanes");
}
