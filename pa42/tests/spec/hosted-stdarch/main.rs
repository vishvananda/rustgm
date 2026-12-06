use std::arch::x86_64::{
    __m128, __m256i, _mm_add_ps, _mm_set_ps, _mm_shuffle_ps, _mm256_add_epi32,
    _mm256_mask_i32gather_epi32, _mm256_set_epi32, _mm256_slli_epi32,
};

#[target_feature(enable = "sse2")]
fn sse() -> [f32; 4] {
    let a = _mm_set_ps(4.0, 3.0, 2.0, 1.0);
    let b = _mm_set_ps(40.0, 30.0, 20.0, 10.0);
    let sum = _mm_add_ps(a, b);
    let result = _mm_shuffle_ps::<0x1b>(sum, sum);
    unsafe { std::mem::transmute::<__m128, [f32; 4]>(result) }
}

#[target_feature(enable = "avx2")]
fn avx2() -> [i32; 8] {
    let a = _mm256_set_epi32(8, 7, 6, 5, 4, 3, 2, 1);
    let b = _mm256_set_epi32(80, 70, 60, 50, 40, 30, 20, 10);
    let sum = _mm256_add_epi32(a, b);
    let result = _mm256_slli_epi32::<3>(sum);
    unsafe { std::mem::transmute::<__m256i, [i32; 8]>(result) }
}

#[target_feature(enable = "avx2")]
fn gather() -> [i32; 8] {
    let values = [70, 71, 72, 73, 74, 75, 76, 77];
    let source = _mm256_set_epi32(7, 6, 5, 4, 3, 2, 1, 0);
    let offsets = _mm256_set_epi32(i32::MIN, 0, 4, i32::MAX, -2, -1, i32::MAX, -3);
    let mask = _mm256_set_epi32(0, -1, i32::MIN, 5, -1, i32::MIN, 1, -1);
    let result =
        unsafe { _mm256_mask_i32gather_epi32::<4>(source, values.as_ptr().add(3), offsets, mask) };
    unsafe { std::mem::transmute::<__m256i, [i32; 8]>(result) }
}

fn main() {
    let [a, b, c, d] = unsafe { sse() };
    println!("{a} {b} {c} {d}");
    let [a, b, c, d, e, f, g, h] = unsafe { avx2() };
    println!("{a} {b} {c} {d} {e} {f} {g} {h}");
    let [a, b, c, d, e, f, g, h] = unsafe { gather() };
    println!("{a} {b} {c} {d} {e} {f} {g} {h}");
}
