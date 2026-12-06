use std::arch::x86_64::*;
use std::{hint::black_box, mem::transmute};

macro_rules! check_shift {
    ($shift:ident, $vector:ty, $lane:ty, $lanes:literal, $shifted:expr, $small:expr, $overflow:expr) => {{
        let mut source = [<$lane>::MIN / 2 + 3; $lanes];
        source[1] = 1;
        let input: $vector = transmute(black_box(source));

        let zero = transmute(black_box([0u64, u64::MAX]));
        assert_eq!(transmute::<_, [$lane; $lanes]>($shift(input, zero)), source);

        let count = transmute(black_box([3u64, u64::MAX]));
        let mut expected = [$shifted; $lanes];
        expected[1] = $small;
        assert_eq!(
            transmute::<_, [$lane; $lanes]>($shift(input, count)),
            expected
        );

        let mut expected = [$overflow; $lanes];
        expected[1] = 0;
        let width = transmute(black_box([u64::from(<$lane>::BITS), 0]));
        assert_eq!(
            transmute::<_, [$lane; $lanes]>($shift(input, width)),
            expected
        );
        let high_count_bit = transmute(black_box([1u64 << 32, 0]));
        assert_eq!(
            transmute::<_, [$lane; $lanes]>($shift(input, high_count_bit)),
            expected
        );
    }};
}

#[target_feature(enable = "sse2")]
fn sse2() {
    unsafe {
        check_shift!(_mm_sll_epi16, __m128i, i16, 8, 24, 8, 0);
        check_shift!(_mm_sll_epi32, __m128i, i32, 4, 24, 8, 0);
        check_shift!(_mm_sll_epi64, __m128i, i64, 2, 24, 8, 0);
        check_shift!(_mm_srl_epi16, __m128i, i16, 8, 0x1800, 0, 0);
        check_shift!(_mm_srl_epi32, __m128i, i32, 4, 0x18000000, 0, 0);
        check_shift!(_mm_srl_epi64, __m128i, i64, 2, 0x1800000000000000, 0, 0);
        check_shift!(_mm_sra_epi16, __m128i, i16, 8, -0x0800, 0, -1);
        check_shift!(_mm_sra_epi32, __m128i, i32, 4, -0x08000000, 0, -1);
    }
}

#[target_feature(enable = "avx2")]
fn avx2() {
    unsafe {
        check_shift!(_mm256_sll_epi16, __m256i, i16, 16, 24, 8, 0);
        check_shift!(_mm256_sll_epi32, __m256i, i32, 8, 24, 8, 0);
        check_shift!(_mm256_sll_epi64, __m256i, i64, 4, 24, 8, 0);
        check_shift!(_mm256_srl_epi16, __m256i, i16, 16, 0x1800, 0, 0);
        check_shift!(_mm256_srl_epi32, __m256i, i32, 8, 0x18000000, 0, 0);
        check_shift!(_mm256_srl_epi64, __m256i, i64, 4, 0x1800000000000000, 0, 0);
        check_shift!(_mm256_sra_epi16, __m256i, i16, 16, -0x0800, 0, -1);
        check_shift!(_mm256_sra_epi32, __m256i, i32, 8, -0x08000000, 0, -1);
    }
}

fn main() {
    unsafe { sse2() };
    unsafe { avx2() };
    println!("16 packed shifts");
}
