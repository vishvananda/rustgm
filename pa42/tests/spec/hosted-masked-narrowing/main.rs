use std::{arch::x86_64::*, mem::transmute, ptr};

macro_rules! check_narrowing {
    (
        $vector:ty, $result:ty, $src:ty, $unsigned_src:ty, $dst:ty,
        $count:literal, $capacity:literal, $mask:ty,
        $($mode:literal => $narrow:ident, $store:ident);+
    ) => {{
        let lower = <$dst>::MIN as $src;
        let upper = <$dst>::MAX as $src;
        let unsigned_limit = (1u64 << <$dst>::BITS) - 1;
        let samples = [
            <$src>::MIN, <$src>::MAX, lower - 1, upper + 1,
            lower, upper, -1, 0, 1, 26,
        ];
        let sentinel = 97 as $dst;
        let mut original = [0 as $src; $count];
        let mut merge = [0 as $dst; $capacity];
        for index in 0..$capacity {
            merge[index] = (40 + index) as $dst;
        }
        for round in 0..samples.len() {
            for index in 0..$count {
                original[index] = samples[(round + index) % samples.len()];
            }
            // Alternating masks test both extremes in even two-lane inputs.
            let mask = (0xd794_aaa9u32 ^ (round as u32 & 1).wrapping_neg()) as $mask;
            unsafe {
                let source = transmute::<[$src; $count], $vector>(original);
                let passthrough = transmute::<[$dst; $capacity], $result>(merge);
                $(
                    let mut destination = [sentinel; $count + 2];
                    let mut expected_store = destination;
                    let mut expected_register = [0 as $dst; $capacity];
                    for index in 0..$count {
                        let value = original[index];
                        let narrowed = match $mode {
                            0 => value as $dst,
                            1 => value.clamp(lower, upper) as $dst,
                            _ => (value as $unsigned_src as u64).min(unsigned_limit) as $dst,
                        };
                        if (mask as u32 >> index) & 1 == 0 {
                            expected_register[index] = merge[index];
                        } else {
                            expected_register[index] = narrowed;
                            expected_store[index + 1] = narrowed;
                        }
                    }
                    assert_eq!(
                        transmute::<$result, [$dst; $capacity]>($narrow(passthrough, mask, source)),
                        expected_register
                    );
                    $store(destination.as_mut_ptr().add(1), mask, source);
                    assert_eq!(destination, expected_store);
                    $store(ptr::null_mut(), 0, source);
                )+
            }
        }
    }};
}

#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
unsafe fn verify() {
    check_narrowing!(
        __m128i, __m128i, i16, u16, i8, 8, 16, u8,
        0 => _mm_mask_cvtepi16_epi8, _mm_mask_cvtepi16_storeu_epi8;
        1 => _mm_mask_cvtsepi16_epi8, _mm_mask_cvtsepi16_storeu_epi8;
        2 => _mm_mask_cvtusepi16_epi8, _mm_mask_cvtusepi16_storeu_epi8
    );
    check_narrowing!(
        __m256i, __m128i, i16, u16, i8, 16, 16, u16,
        0 => _mm256_mask_cvtepi16_epi8, _mm256_mask_cvtepi16_storeu_epi8;
        1 => _mm256_mask_cvtsepi16_epi8, _mm256_mask_cvtsepi16_storeu_epi8;
        2 => _mm256_mask_cvtusepi16_epi8, _mm256_mask_cvtusepi16_storeu_epi8
    );
    check_narrowing!(
        __m512i, __m256i, i16, u16, i8, 32, 32, u32,
        0 => _mm512_mask_cvtepi16_epi8, _mm512_mask_cvtepi16_storeu_epi8;
        1 => _mm512_mask_cvtsepi16_epi8, _mm512_mask_cvtsepi16_storeu_epi8;
        2 => _mm512_mask_cvtusepi16_epi8, _mm512_mask_cvtusepi16_storeu_epi8
    );
    check_narrowing!(
        __m128i, __m128i, i32, u32, i8, 4, 16, u8,
        0 => _mm_mask_cvtepi32_epi8, _mm_mask_cvtepi32_storeu_epi8;
        1 => _mm_mask_cvtsepi32_epi8, _mm_mask_cvtsepi32_storeu_epi8;
        2 => _mm_mask_cvtusepi32_epi8, _mm_mask_cvtusepi32_storeu_epi8
    );
    check_narrowing!(
        __m256i, __m128i, i32, u32, i8, 8, 16, u8,
        0 => _mm256_mask_cvtepi32_epi8, _mm256_mask_cvtepi32_storeu_epi8;
        1 => _mm256_mask_cvtsepi32_epi8, _mm256_mask_cvtsepi32_storeu_epi8;
        2 => _mm256_mask_cvtusepi32_epi8, _mm256_mask_cvtusepi32_storeu_epi8
    );
    check_narrowing!(
        __m512i, __m128i, i32, u32, i8, 16, 16, u16,
        0 => _mm512_mask_cvtepi32_epi8, _mm512_mask_cvtepi32_storeu_epi8;
        1 => _mm512_mask_cvtsepi32_epi8, _mm512_mask_cvtsepi32_storeu_epi8;
        2 => _mm512_mask_cvtusepi32_epi8, _mm512_mask_cvtusepi32_storeu_epi8
    );
    check_narrowing!(
        __m128i, __m128i, i32, u32, i16, 4, 8, u8,
        0 => _mm_mask_cvtepi32_epi16, _mm_mask_cvtepi32_storeu_epi16;
        1 => _mm_mask_cvtsepi32_epi16, _mm_mask_cvtsepi32_storeu_epi16;
        2 => _mm_mask_cvtusepi32_epi16, _mm_mask_cvtusepi32_storeu_epi16
    );
    check_narrowing!(
        __m256i, __m128i, i32, u32, i16, 8, 8, u8,
        0 => _mm256_mask_cvtepi32_epi16, _mm256_mask_cvtepi32_storeu_epi16;
        1 => _mm256_mask_cvtsepi32_epi16, _mm256_mask_cvtsepi32_storeu_epi16;
        2 => _mm256_mask_cvtusepi32_epi16, _mm256_mask_cvtusepi32_storeu_epi16
    );
    check_narrowing!(
        __m512i, __m256i, i32, u32, i16, 16, 16, u16,
        0 => _mm512_mask_cvtepi32_epi16, _mm512_mask_cvtepi32_storeu_epi16;
        1 => _mm512_mask_cvtsepi32_epi16, _mm512_mask_cvtsepi32_storeu_epi16;
        2 => _mm512_mask_cvtusepi32_epi16, _mm512_mask_cvtusepi32_storeu_epi16
    );
    check_narrowing!(
        __m128i, __m128i, i64, u64, i8, 2, 16, u8,
        0 => _mm_mask_cvtepi64_epi8, _mm_mask_cvtepi64_storeu_epi8;
        1 => _mm_mask_cvtsepi64_epi8, _mm_mask_cvtsepi64_storeu_epi8;
        2 => _mm_mask_cvtusepi64_epi8, _mm_mask_cvtusepi64_storeu_epi8
    );
    check_narrowing!(
        __m256i, __m128i, i64, u64, i8, 4, 16, u8,
        0 => _mm256_mask_cvtepi64_epi8, _mm256_mask_cvtepi64_storeu_epi8;
        1 => _mm256_mask_cvtsepi64_epi8, _mm256_mask_cvtsepi64_storeu_epi8;
        2 => _mm256_mask_cvtusepi64_epi8, _mm256_mask_cvtusepi64_storeu_epi8
    );
    check_narrowing!(
        __m512i, __m128i, i64, u64, i8, 8, 16, u8,
        0 => _mm512_mask_cvtepi64_epi8, _mm512_mask_cvtepi64_storeu_epi8;
        1 => _mm512_mask_cvtsepi64_epi8, _mm512_mask_cvtsepi64_storeu_epi8;
        2 => _mm512_mask_cvtusepi64_epi8, _mm512_mask_cvtusepi64_storeu_epi8
    );
    check_narrowing!(
        __m128i, __m128i, i64, u64, i16, 2, 8, u8,
        0 => _mm_mask_cvtepi64_epi16, _mm_mask_cvtepi64_storeu_epi16;
        1 => _mm_mask_cvtsepi64_epi16, _mm_mask_cvtsepi64_storeu_epi16;
        2 => _mm_mask_cvtusepi64_epi16, _mm_mask_cvtusepi64_storeu_epi16
    );
    check_narrowing!(
        __m256i, __m128i, i64, u64, i16, 4, 8, u8,
        0 => _mm256_mask_cvtepi64_epi16, _mm256_mask_cvtepi64_storeu_epi16;
        1 => _mm256_mask_cvtsepi64_epi16, _mm256_mask_cvtsepi64_storeu_epi16;
        2 => _mm256_mask_cvtusepi64_epi16, _mm256_mask_cvtusepi64_storeu_epi16
    );
    check_narrowing!(
        __m512i, __m128i, i64, u64, i16, 8, 8, u8,
        0 => _mm512_mask_cvtepi64_epi16, _mm512_mask_cvtepi64_storeu_epi16;
        1 => _mm512_mask_cvtsepi64_epi16, _mm512_mask_cvtsepi64_storeu_epi16;
        2 => _mm512_mask_cvtusepi64_epi16, _mm512_mask_cvtusepi64_storeu_epi16
    );
    check_narrowing!(
        __m128i, __m128i, i64, u64, i32, 2, 4, u8,
        0 => _mm_mask_cvtepi64_epi32, _mm_mask_cvtepi64_storeu_epi32;
        1 => _mm_mask_cvtsepi64_epi32, _mm_mask_cvtsepi64_storeu_epi32;
        2 => _mm_mask_cvtusepi64_epi32, _mm_mask_cvtusepi64_storeu_epi32
    );
    check_narrowing!(
        __m256i, __m128i, i64, u64, i32, 4, 4, u8,
        0 => _mm256_mask_cvtepi64_epi32, _mm256_mask_cvtepi64_storeu_epi32;
        1 => _mm256_mask_cvtsepi64_epi32, _mm256_mask_cvtsepi64_storeu_epi32;
        2 => _mm256_mask_cvtusepi64_epi32, _mm256_mask_cvtusepi64_storeu_epi32
    );
    check_narrowing!(
        __m512i, __m256i, i64, u64, i32, 8, 8, u8,
        0 => _mm512_mask_cvtepi64_epi32, _mm512_mask_cvtepi64_storeu_epi32;
        1 => _mm512_mask_cvtsepi64_epi32, _mm512_mask_cvtsepi64_storeu_epi32;
        2 => _mm512_mask_cvtusepi64_epi32, _mm512_mask_cvtusepi64_storeu_epi32
    );
}

fn main() {
    unsafe { verify() };
    println!("masked narrowing preserved saturation, merge lanes and exact stores");
}
