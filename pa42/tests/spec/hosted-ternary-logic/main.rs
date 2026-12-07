use std::{
    arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_mask_ternarylogic_epi32, _mm_mask_ternarylogic_epi64,
        _mm_maskz_ternarylogic_epi32, _mm_maskz_ternarylogic_epi64, _mm_ternarylogic_epi32,
        _mm_ternarylogic_epi64, _mm256_mask_ternarylogic_epi32, _mm256_mask_ternarylogic_epi64,
        _mm256_maskz_ternarylogic_epi32, _mm256_maskz_ternarylogic_epi64,
        _mm256_ternarylogic_epi32, _mm256_ternarylogic_epi64, _mm512_mask_ternarylogic_epi32,
        _mm512_mask_ternarylogic_epi64, _mm512_maskz_ternarylogic_epi32,
        _mm512_maskz_ternarylogic_epi64, _mm512_ternarylogic_epi32, _mm512_ternarylogic_epi64,
    },
    hint::black_box,
    mem::transmute,
};

macro_rules! check {
    ($vector:ty, $word:ty, $length:literal, $mask:expr, $full:ident, $merge:ident, $zero:ident) => {{
        let mut a = [0 as $word; $length];
        let mut b = [0 as $word; $length];
        let mut c = [0 as $word; $length];
        let mut lane = 0;
        while lane < $length {
            a[lane] = 0xf0f0_f0f0_f0f0_f0f0u64 as $word ^ lane as $word;
            b[lane] = 0xcccc_cccc_cccc_ccccu64 as $word ^ ((lane as $word + 1) << 9);
            c[lane] = 0xaaaa_aaaa_aaaa_aaaau64 as $word ^ ((lane as $word + 2) << 19);
            lane += 1;
        }
        let a = black_box(a);
        let b = black_box(b);
        let c = black_box(c);
        let mask = black_box($mask);
        let (full, merged, zeroed) = unsafe {
            let bit_a = transmute::<[$word; $length], $vector>(a);
            let bit_b = transmute::<[$word; $length], $vector>(b);
            let bit_c = transmute::<[$word; $length], $vector>(c);
            (
                transmute::<$vector, [$word; $length]>($full::<0xca>(bit_a, bit_b, bit_c)),
                transmute::<$vector, [$word; $length]>($merge::<0xca>(bit_a, mask, bit_b, bit_c)),
                transmute::<$vector, [$word; $length]>($zero::<0xca>(mask, bit_a, bit_b, bit_c)),
            )
        };
        let mut lane = 0;
        while lane < $length {
            let expected = (a[lane] & b[lane]) | (!a[lane] & c[lane]);
            assert_eq!(full[lane], expected);
            if (mask >> lane) & 1 != 0 {
                assert_eq!(merged[lane], expected);
                assert_eq!(zeroed[lane], expected);
            } else {
                assert_eq!(merged[lane], a[lane]);
                assert_eq!(zeroed[lane], 0);
            }
            lane += 1;
        }
    }};
}

#[target_feature(enable = "avx512f,avx512vl")]
fn verify_narrow() {
    check!(
        __m128i,
        u32,
        4,
        0b1100_1010u8,
        _mm_ternarylogic_epi32,
        _mm_mask_ternarylogic_epi32,
        _mm_maskz_ternarylogic_epi32
    );
    check!(
        __m128i,
        u64,
        2,
        0b1100_1001u8,
        _mm_ternarylogic_epi64,
        _mm_mask_ternarylogic_epi64,
        _mm_maskz_ternarylogic_epi64
    );
    check!(
        __m256i,
        u32,
        8,
        0b1011_0100u8,
        _mm256_ternarylogic_epi32,
        _mm256_mask_ternarylogic_epi32,
        _mm256_maskz_ternarylogic_epi32
    );
    check!(
        __m256i,
        u64,
        4,
        0b1100_0101u8,
        _mm256_ternarylogic_epi64,
        _mm256_mask_ternarylogic_epi64,
        _mm256_maskz_ternarylogic_epi64
    );
}

#[target_feature(enable = "avx512f")]
fn verify_wide() {
    check!(
        __m512i,
        u32,
        16,
        0b1001_1011_0010_0110u16,
        _mm512_ternarylogic_epi32,
        _mm512_mask_ternarylogic_epi32,
        _mm512_maskz_ternarylogic_epi32
    );
    check!(
        __m512i,
        u64,
        8,
        0b0100_1011u8,
        _mm512_ternarylogic_epi64,
        _mm512_mask_ternarylogic_epi64,
        _mm512_maskz_ternarylogic_epi64
    );
}

fn main() {
    if std::is_x86_feature_detected!("avx512f") {
        unsafe { verify_wide() };
        if std::is_x86_feature_detected!("avx512vl") {
            unsafe { verify_narrow() };
        }
    }
    println!("ternary logic fixture completed");
}
