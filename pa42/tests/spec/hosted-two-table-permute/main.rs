use std::{arch::x86_64::*, hint::black_box, mem::transmute};

macro_rules! check {
    ($data:ty, $indices:ty, $word:ty, $lanes:literal, $left:expr, $right:expr, $op:ident) => {{
        let mut left = [0 as $word; $lanes];
        let mut right = [0 as $word; $lanes];
        let mut selectors = [0 as $word; $lanes];
        let index_mask = (2 * $lanes - 1) as $word;
        let mut lane = 0;
        while lane < $lanes {
            left[lane] = ($left as $word) ^ lane as $word;
            right[lane] = ($right as $word) ^ lane as $word;
            let table = (lane & 1) * $lanes;
            selectors[lane] = !index_mask | (table + $lanes - lane - 1) as $word;
            lane += 1;
        }
        let left = black_box(left);
        let right = black_box(right);
        let selectors = black_box(selectors);
        let actual = unsafe {
            let a = transmute::<[$word; $lanes], $data>(left);
            let b = transmute::<[$word; $lanes], $data>(right);
            let index = transmute::<[$word; $lanes], $indices>(selectors);
            transmute::<$data, [$word; $lanes]>($op(a, index, b))
        };
        let mut lane = 0;
        while lane < $lanes {
            let selected = (selectors[lane] & index_mask) as usize;
            let expected = if selected < $lanes {
                left[selected]
            } else {
                right[selected - $lanes]
            };
            assert_eq!(actual[lane], expected);
            lane += 1;
        }
    }};
}

#[target_feature(enable = "avx512f,avx512vl")]
fn check_narrow() {
    check!(
        __m128i,
        __m128i,
        u32,
        4,
        0x1234u32,
        0x4321u32,
        _mm_permutex2var_epi32
    );
    check!(
        __m256i,
        __m256i,
        u32,
        8,
        0x1234u32,
        0x4321u32,
        _mm256_permutex2var_epi32
    );
    check!(
        __m128i,
        __m128i,
        u64,
        2,
        0x1234u64,
        0x4321u64,
        _mm_permutex2var_epi64
    );
    check!(
        __m256i,
        __m256i,
        u64,
        4,
        0x1234u64,
        0x4321u64,
        _mm256_permutex2var_epi64
    );
    check!(
        __m128,
        __m128i,
        u32,
        4,
        0x7f80_1000u32,
        0x8000_0000u32,
        _mm_permutex2var_ps
    );
    check!(
        __m256,
        __m256i,
        u32,
        8,
        0x7f80_1000u32,
        0x8000_0000u32,
        _mm256_permutex2var_ps
    );
    check!(
        __m128d,
        __m128i,
        u64,
        2,
        0x7ff0_0000_0000_0010u64,
        0x8000_0000_0000_0000u64,
        _mm_permutex2var_pd
    );
    check!(
        __m256d,
        __m256i,
        u64,
        4,
        0x7ff0_0000_0000_0010u64,
        0x8000_0000_0000_0000u64,
        _mm256_permutex2var_pd
    );
}

#[target_feature(enable = "avx512f")]
fn check_wide() {
    check!(
        __m512i,
        __m512i,
        u32,
        16,
        0x1234u32,
        0x4321u32,
        _mm512_permutex2var_epi32
    );
    check!(
        __m512i,
        __m512i,
        u64,
        8,
        0x1234u64,
        0x4321u64,
        _mm512_permutex2var_epi64
    );
    check!(
        __m512,
        __m512i,
        u32,
        16,
        0x7f80_1000u32,
        0x8000_0000u32,
        _mm512_permutex2var_ps
    );
    check!(
        __m512d,
        __m512i,
        u64,
        8,
        0x7ff0_0000_0000_0010u64,
        0x8000_0000_0000_0000u64,
        _mm512_permutex2var_pd
    );
}

#[target_feature(enable = "avx512f,avx512bw,avx512vbmi,avx512vl")]
fn check_narrow_bytes_words() {
    check!(
        __m128i,
        __m128i,
        u8,
        16,
        0x10u8,
        0xa0u8,
        _mm_permutex2var_epi8
    );
    check!(
        __m256i,
        __m256i,
        u8,
        32,
        0x10u8,
        0xa0u8,
        _mm256_permutex2var_epi8
    );
    check!(
        __m128i,
        __m128i,
        u16,
        8,
        0x1234u16,
        0x4321u16,
        _mm_permutex2var_epi16
    );
    check!(
        __m256i,
        __m256i,
        u16,
        16,
        0x1234u16,
        0x4321u16,
        _mm256_permutex2var_epi16
    );
}

#[target_feature(enable = "avx512f,avx512bw,avx512vbmi")]
fn check_wide_bytes_words() {
    check!(
        __m512i,
        __m512i,
        u8,
        64,
        0x10u8,
        0xa0u8,
        _mm512_permutex2var_epi8
    );
    check!(
        __m512i,
        __m512i,
        u16,
        32,
        0x1234u16,
        0x4321u16,
        _mm512_permutex2var_epi16
    );
}

fn main() {
    if std::is_x86_feature_detected!("avx512f") {
        unsafe { check_wide() };
        let narrow = std::is_x86_feature_detected!("avx512vl");
        if narrow {
            unsafe { check_narrow() };
        }
        if std::is_x86_feature_detected!("avx512bw") && std::is_x86_feature_detected!("avx512vbmi")
        {
            unsafe { check_wide_bytes_words() };
            if narrow {
                unsafe { check_narrow_bytes_words() };
            }
        }
    }
    println!("two-table vector permutation fixture completed");
}
