use std::arch::x86_64::*;
use std::mem::transmute;

#[target_feature(enable = "avx512bf16,avx512vl")]
fn observe() -> u16 {
    let lo4: __m128 = unsafe { transmute([1.0f32; 4]) };
    let hi4: __m128 = unsafe { transmute([2.0f32; 4]) };
    let lo8: __m256 = unsafe { transmute([1.0f32; 8]) };
    let hi8: __m256 = unsafe { transmute([2.0f32; 8]) };
    let lo16: __m512 = unsafe { transmute([1.0f32; 16]) };
    let hi16: __m512 = unsafe { transmute([2.0f32; 16]) };

    let pair4 = _mm_cvtne2ps_pbh(lo4, hi4);
    let pair8 = _mm256_cvtne2ps_pbh(lo8, hi8);
    let pair16 = _mm512_cvtne2ps_pbh(lo16, hi16);
    let words4: [u16; 8] = unsafe { transmute(pair4) };
    let words8: [u16; 16] = unsafe { transmute(pair8) };
    let words16: [u16; 32] = unsafe { transmute(pair16) };
    assert_eq!(
        (&words4[..4], &words4[4..]),
        (&[0x4000; 4][..], &[0x3f80; 4][..])
    );
    assert_eq!(
        (&words8[..8], &words8[8..]),
        (&[0x4000; 8][..], &[0x3f80; 8][..])
    );
    assert_eq!(
        (&words16[..16], &words16[16..]),
        (&[0x4000; 16][..], &[0x3f80; 16][..])
    );

    let merge: __m128bh = unsafe { transmute([0x3f00u16; 8]) };
    let single4: [u16; 8] = unsafe { transmute(_mm_mask_cvtneps_pbh(merge, 0xf5, lo4)) };
    let single8: [u16; 8] = unsafe { transmute(_mm256_cvtneps_pbh(hi8)) };
    let single16: [u16; 16] = unsafe { transmute(_mm512_cvtneps_pbh(hi16)) };
    assert_eq!(single4, [0x3f80, 0x3f00, 0x3f80, 0x3f00, 0, 0, 0, 0]);
    assert_eq!(single8, [0x4000; 8]);
    assert_eq!(single16, [0x4000; 16]);

    let dot4: [f32; 4] = unsafe { transmute(_mm_dpbf16_ps(lo4, pair4, pair4)) };
    let dot8: [f32; 8] = unsafe { transmute(_mm256_dpbf16_ps(lo8, pair8, pair8)) };
    let dot16: [f32; 16] = unsafe { transmute(_mm512_dpbf16_ps(lo16, pair16, pair16)) };
    assert_eq!(dot4, [9.0, 9.0, 3.0, 3.0]);
    assert_eq!(dot8, [9.0, 9.0, 9.0, 9.0, 3.0, 3.0, 3.0, 3.0]);
    assert_eq!((&dot16[..8], &dot16[8..]), (&[9.0; 8][..], &[3.0; 8][..]));
    single4[0]
}

fn main() {
    let first = unsafe { observe() };
    println!("bf16 {first:04x}");
}
