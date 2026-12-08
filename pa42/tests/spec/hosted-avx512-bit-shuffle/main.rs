use std::arch::x86_64::*;
use std::mem::transmute;

#[target_feature(enable = "avx512bitalg,avx512vl")]
fn verify() -> u64 {
    let block = [0u8, 1, 63, 64, 127, 3, 7, 62];
    let bits = 0x8000_0000_0000_0001u64;
    let a: __m128i = unsafe { transmute([bits; 2]) };
    let b: __m128i = unsafe { transmute([block; 2]) };
    assert_eq!(_mm_bitshuffle_epi64_mask(a, b), 0x1d1d);

    let a: __m256i = unsafe { transmute([bits; 4]) };
    let b: __m256i = unsafe { transmute([block; 4]) };
    assert_eq!(
        _mm256_mask_bitshuffle_epi64_mask(0xffff_00ff, a, b),
        0x1d1d_001d
    );

    let a: __m512i = unsafe { transmute([bits; 8]) };
    let b: __m512i = unsafe { transmute([block; 8]) };
    _mm512_bitshuffle_epi64_mask(a, b)
}

fn main() {
    let mask = unsafe { verify() };
    println!("{mask:016x}");
}
