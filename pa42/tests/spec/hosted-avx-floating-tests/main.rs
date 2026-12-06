use std::{arch::x86_64::*, hint::black_box, mem::transmute};

#[target_feature(enable = "avx")]
fn observe() {
    let a = black_box([0x7fc0_0011_u32, 0x8000_0000, 0, 0, 0, 0, 7, 0]);
    let b = black_box([0xffff_u32, 0x8000_0000, 0, 0, 0, 0, 0xff80_0000, 0]);
    let a: __m256 = unsafe { transmute(a) };
    let b: __m256 = unsafe { transmute(b) };
    assert_eq!(_mm256_testz_ps(a, b), 0);
    assert_eq!(_mm256_testc_ps(a, b), 0);
    assert_eq!(_mm256_testnzc_ps(a, b), 1);
    assert_eq!(_mm256_testc_ps(b, a), 1);
    let signless = black_box([0x7fff_ffff_u32; 8]);
    let signless: __m256 = unsafe { transmute(signless) };
    assert_eq!(_mm256_testz_ps(a, signless), 1);
    assert_eq!(_mm256_testc_ps(a, signless), 1);
    assert_eq!(_mm256_testnzc_ps(a, signless), 0);

    let sign = 0x8000_0000_0000_0000_u64;
    let a = black_box([0x7ff8_0000_0000_1173_u64, 1, 2, sign]);
    let b = black_box([sign, 7, 9, 0xfff0_0000_0000_0000]);
    let a: __m256d = unsafe { transmute(a) };
    let b: __m256d = unsafe { transmute(b) };
    assert_eq!(_mm256_testz_pd(a, b), 0);
    assert_eq!(_mm256_testc_pd(a, b), 0);
    assert_eq!(_mm256_testnzc_pd(a, b), 1);
    assert_eq!(_mm256_testc_pd(b, a), 1);
    let signless = black_box([0x7fff_ffff_ffff_ffff_u64; 4]);
    let signless: __m256d = unsafe { transmute(signless) };
    assert_eq!(_mm256_testz_pd(a, signless), 1);
    assert_eq!(_mm256_testc_pd(a, signless), 1);
    assert_eq!(_mm256_testnzc_pd(a, signless), 0);

    let a = black_box([0x8000_0000_u32, 0, 0x7fff_ffff, 3]);
    let b = black_box([0xff80_0000_u32, 0, 0x8000_0000, 9]);
    let a: __m128 = unsafe { transmute(a) };
    let b: __m128 = unsafe { transmute(b) };
    assert_eq!(_mm_testnzc_ps(a, b), 1);
    assert_eq!(_mm_testnzc_ps(b, a), 0);

    let a = black_box([0x7ff8_0000_0000_1173_u64, sign]);
    let b = black_box([sign, 0xfff0_0000_0000_0000]);
    let a: __m128d = unsafe { transmute(a) };
    let b: __m128d = unsafe { transmute(b) };
    assert_eq!(_mm_testnzc_pd(a, b), 1);
    assert_eq!(_mm_testnzc_pd(b, a), 0);
}

fn main() {
    unsafe { observe() };
    println!("eight original AVX floating tests checked sign bits and flag polarity");
}
