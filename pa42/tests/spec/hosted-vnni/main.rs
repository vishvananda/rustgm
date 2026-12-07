use std::{arch::x86_64::*, mem::transmute};

macro_rules! check_dot_product {
    ($vector:ty, $left:ty, $right:ty, $count:literal, $group:literal, $unsigned:literal,
     $wrap:ident, $saturate:ident) => {{
        let mut left = [0 as $left; $count * $group];
        let mut right = [0 as $right; $count * $group];
        let mut accumulator = [0i32; $count];
        let mut wrapped = accumulator;
        let mut saturated = accumulator;
        for lane in 0..$count {
            accumulator[lane] = match lane % 4 {
                0 => i32::MAX - 3,
                1 => i32::MIN + 3,
                2 => -6,
                _ => 23,
            };
            let mut sum = if $unsigned {
                accumulator[lane] as u32 as i64
            } else {
                accumulator[lane] as i64
            };
            for ordinal in 0..$group {
                let index = lane * $group + ordinal;
                left[index] = match lane % 4 {
                    0 | 1 => <$left>::MAX,
                    2 => <$left>::MIN,
                    _ => (ordinal + lane + 2) as $left,
                };
                right[index] = match lane % 4 {
                    0 | 2 => <$right>::MAX,
                    1 if <$right>::MIN != 0 => <$right>::MIN,
                    _ => (ordinal + lane + 3) as $right,
                };
                sum += left[index] as i64 * right[index] as i64;
            }
            wrapped[lane] = sum as i32;
            saturated[lane] = if $unsigned {
                sum.min(u32::MAX as i64) as i32
            } else {
                sum.clamp(i32::MIN as i64, i32::MAX as i64) as i32
            };
        }
        unsafe {
            let accumulator = transmute::<[i32; $count], $vector>(accumulator);
            let left = transmute::<[$left; $count * $group], $vector>(left);
            let right = transmute::<[$right; $count * $group], $vector>(right);
            assert_eq!(
                transmute::<$vector, [i32; $count]>($wrap(accumulator, left, right)),
                wrapped
            );
            assert_eq!(
                transmute::<$vector, [i32; $count]>($saturate(accumulator, left, right)),
                saturated
            );
        }
    }};
}

#[target_feature(enable = "avx512vnni,avx512vl")]
unsafe fn avx512_vnni() {
    check_dot_product!(
        __m128i,
        u8,
        i8,
        4,
        4,
        false,
        _mm_dpbusd_epi32,
        _mm_dpbusds_epi32
    );
    check_dot_product!(
        __m256i,
        u8,
        i8,
        8,
        4,
        false,
        _mm256_dpbusd_epi32,
        _mm256_dpbusds_epi32
    );
    check_dot_product!(
        __m512i,
        u8,
        i8,
        16,
        4,
        false,
        _mm512_dpbusd_epi32,
        _mm512_dpbusds_epi32
    );
    check_dot_product!(
        __m128i,
        i16,
        i16,
        4,
        2,
        false,
        _mm_dpwssd_epi32,
        _mm_dpwssds_epi32
    );
    check_dot_product!(
        __m256i,
        i16,
        i16,
        8,
        2,
        false,
        _mm256_dpwssd_epi32,
        _mm256_dpwssds_epi32
    );
    check_dot_product!(
        __m512i,
        i16,
        i16,
        16,
        2,
        false,
        _mm512_dpwssd_epi32,
        _mm512_dpwssds_epi32
    );
}

#[target_feature(enable = "avxvnni")]
unsafe fn avx_vnni() {
    check_dot_product!(
        __m128i,
        u8,
        i8,
        4,
        4,
        false,
        _mm_dpbusd_avx_epi32,
        _mm_dpbusds_avx_epi32
    );
    check_dot_product!(
        __m256i,
        u8,
        i8,
        8,
        4,
        false,
        _mm256_dpbusd_avx_epi32,
        _mm256_dpbusds_avx_epi32
    );
    check_dot_product!(
        __m128i,
        i16,
        i16,
        4,
        2,
        false,
        _mm_dpwssd_avx_epi32,
        _mm_dpwssds_avx_epi32
    );
    check_dot_product!(
        __m256i,
        i16,
        i16,
        8,
        2,
        false,
        _mm256_dpwssd_avx_epi32,
        _mm256_dpwssds_avx_epi32
    );
}

#[target_feature(enable = "avxvnniint8")]
unsafe fn byte_vnni() {
    check_dot_product!(
        __m128i,
        i8,
        i8,
        4,
        4,
        false,
        _mm_dpbssd_epi32,
        _mm_dpbssds_epi32
    );
    check_dot_product!(
        __m256i,
        i8,
        i8,
        8,
        4,
        false,
        _mm256_dpbssd_epi32,
        _mm256_dpbssds_epi32
    );
    check_dot_product!(
        __m128i,
        i8,
        u8,
        4,
        4,
        false,
        _mm_dpbsud_epi32,
        _mm_dpbsuds_epi32
    );
    check_dot_product!(
        __m256i,
        i8,
        u8,
        8,
        4,
        false,
        _mm256_dpbsud_epi32,
        _mm256_dpbsuds_epi32
    );
    check_dot_product!(
        __m128i,
        u8,
        u8,
        4,
        4,
        true,
        _mm_dpbuud_epi32,
        _mm_dpbuuds_epi32
    );
    check_dot_product!(
        __m256i,
        u8,
        u8,
        8,
        4,
        true,
        _mm256_dpbuud_epi32,
        _mm256_dpbuuds_epi32
    );
}

#[target_feature(enable = "avxvnniint16")]
unsafe fn word_vnni() {
    check_dot_product!(
        __m128i,
        i16,
        u16,
        4,
        2,
        false,
        _mm_dpwsud_epi32,
        _mm_dpwsuds_epi32
    );
    check_dot_product!(
        __m256i,
        i16,
        u16,
        8,
        2,
        false,
        _mm256_dpwsud_epi32,
        _mm256_dpwsuds_epi32
    );
    check_dot_product!(
        __m128i,
        u16,
        i16,
        4,
        2,
        false,
        _mm_dpwusd_epi32,
        _mm_dpwusds_epi32
    );
    check_dot_product!(
        __m256i,
        u16,
        i16,
        8,
        2,
        false,
        _mm256_dpwusd_epi32,
        _mm256_dpwusds_epi32
    );
    check_dot_product!(
        __m128i,
        u16,
        u16,
        4,
        2,
        true,
        _mm_dpwuud_epi32,
        _mm_dpwuuds_epi32
    );
    check_dot_product!(
        __m256i,
        u16,
        u16,
        8,
        2,
        true,
        _mm256_dpwuud_epi32,
        _mm256_dpwuuds_epi32
    );
}

fn main() {
    if is_x86_feature_detected!("avx512vnni") && is_x86_feature_detected!("avx512vl") {
        unsafe { avx512_vnni() };
    }
    if is_x86_feature_detected!("avxvnni") {
        unsafe { avx_vnni() };
    }
    if is_x86_feature_detected!("avxvnniint8") {
        unsafe { byte_vnni() };
    }
    if is_x86_feature_detected!("avxvnniint16") {
        unsafe { word_vnni() };
    }
    println!("supported VNNI dot products matched their exact lane arithmetic");
}
