use std::{
    arch::x86_64::{__m256, _mm256_add_ps, _mm256_zeroall, _mm256_zeroupper},
    hint::black_box,
    mem::transmute,
};

#[target_feature(enable = "avx")]
fn across_register_hints() {
    let first = black_box([1.0_f32, 2.0, 3.0, 4.0, 11.0, 12.0, 13.0, 14.0]);
    let second = black_box([2.0_f32, 4.0, 6.0, 8.0, 22.0, 24.0, 26.0, 28.0]);
    let first: __m256 = unsafe { transmute(first) };
    let second: __m256 = unsafe { transmute(second) };
    let sum = _mm256_add_ps(first, second);
    _mm256_zeroall();
    let doubled = _mm256_add_ps(sum, sum);
    _mm256_zeroupper();
    let result = _mm256_add_ps(doubled, first);
    assert_eq!(
        unsafe { transmute::<_, [f32; 8]>(result) },
        [7.0, 14.0, 21.0, 28.0, 77.0, 84.0, 91.0, 98.0],
    );
}

fn main() {
    unsafe { across_register_hints() };
    println!("AVX zero instructions preserved eight live lanes");
}
