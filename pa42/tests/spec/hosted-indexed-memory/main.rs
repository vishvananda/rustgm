use std::{arch::x86_64::*, mem::transmute};

macro_rules! check_indexed {
    (
        $vector:ty, $index_vector:ty, $bits:ty, $lane:ty, $offset:ty,
        $lanes:literal, $offsets:literal, $active:literal,
        $scale:literal, $mask:ty, $seed:expr, $gather:ident, $scatter:ident
    ) => {{
        let mask = 0xdb6du16 as $mask;
        let mut offsets = [1_000_000_000 as $offset; $offsets];
        let mut memory = [0 as $bits; 40];
        let mut source = [0 as $bits; $lanes];
        for index in 0..memory.len() {
            memory[index] = $seed ^ (index as $bits);
        }
        memory[2] = (1 as $bits) << (<$bits>::BITS - 1);
        for index in 0..$lanes {
            source[index] = !($seed ^ (index as $bits));
        }
        let mut expected_gather = source;
        let mut destination = [0x51 as $bits; 40];
        let mut expected_scatter = destination;
        for lane in 0..$active {
            if ((mask as u16) >> lane) & 1 != 0 {
                let displacement = (lane as isize - 8) * 2;
                let element = (18 + displacement) as usize;
                offsets[lane] = (displacement * (size_of::<$bits>() as isize / $scale)) as $offset;
                expected_gather[lane] = memory[element];
                expected_scatter[element] = source[lane];
            }
        }
        // In 128-bit dword-data/qword-index forms, only the lower
        // two lanes participate even when upper mask bits are set.
        for lane in $active..$lanes {
            expected_gather[lane] = 0;
        }
        unsafe {
            let indices = transmute::<[$offset; $offsets], $index_vector>(offsets);
            let data = transmute::<[$bits; $lanes], $vector>(source);
            let base = memory.as_ptr().add(18).cast::<$lane>();
            let actual = $gather::<$scale>(data, mask, indices, base);
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>(actual),
                expected_gather
            );
            let base = destination.as_mut_ptr().add(18).cast::<$lane>();
            // Reuse indices and original mask after gather consumed its hardware mask.
            $scatter::<$scale>(base, mask, indices, data);
            assert_eq!(destination, expected_scatter);
        }
    }};
}

#[target_feature(enable = "avx512f,avx512vl")]
unsafe fn verify_128() {
    check_indexed!(
        __m128i,
        __m128i,
        u32,
        i32,
        i32,
        4,
        4,
        4,
        1,
        u8,
        0x5ea0_7000u32,
        _mm_mmask_i32gather_epi32,
        _mm_mask_i32scatter_epi32
    );
    check_indexed!(
        __m128i,
        __m128i,
        u64,
        i64,
        i32,
        2,
        4,
        2,
        4,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm_mmask_i32gather_epi64,
        _mm_mask_i32scatter_epi64
    );
    check_indexed!(
        __m128,
        __m128i,
        u32,
        f32,
        i32,
        4,
        4,
        4,
        1,
        u8,
        0x7fc0_0000u32,
        _mm_mmask_i32gather_ps,
        _mm_mask_i32scatter_ps
    );
    check_indexed!(
        __m128d,
        __m128i,
        u64,
        f64,
        i32,
        2,
        4,
        2,
        4,
        u8,
        0x7ff8_0000_0000_0000u64,
        _mm_mmask_i32gather_pd,
        _mm_mask_i32scatter_pd
    );
    check_indexed!(
        __m128i,
        __m128i,
        u32,
        i32,
        i64,
        4,
        2,
        2,
        2,
        u8,
        0x5ea0_7000u32,
        _mm_mmask_i64gather_epi32,
        _mm_mask_i64scatter_epi32
    );
    check_indexed!(
        __m128i,
        __m128i,
        u64,
        i64,
        i64,
        2,
        2,
        2,
        8,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm_mmask_i64gather_epi64,
        _mm_mask_i64scatter_epi64
    );
    check_indexed!(
        __m128,
        __m128i,
        u32,
        f32,
        i64,
        4,
        2,
        2,
        2,
        u8,
        0x7fc0_0000u32,
        _mm_mmask_i64gather_ps,
        _mm_mask_i64scatter_ps
    );
    check_indexed!(
        __m128d,
        __m128i,
        u64,
        f64,
        i64,
        2,
        2,
        2,
        8,
        u8,
        0x7ff8_0000_0000_0000u64,
        _mm_mmask_i64gather_pd,
        _mm_mask_i64scatter_pd
    );
}

#[target_feature(enable = "avx512f,avx512vl")]
unsafe fn verify_256() {
    check_indexed!(
        __m256i,
        __m256i,
        u32,
        i32,
        i32,
        8,
        8,
        8,
        1,
        u8,
        0x5ea0_7000u32,
        _mm256_mmask_i32gather_epi32,
        _mm256_mask_i32scatter_epi32
    );
    check_indexed!(
        __m256i,
        __m128i,
        u64,
        i64,
        i32,
        4,
        4,
        4,
        4,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm256_mmask_i32gather_epi64,
        _mm256_mask_i32scatter_epi64
    );
    check_indexed!(
        __m256,
        __m256i,
        u32,
        f32,
        i32,
        8,
        8,
        8,
        1,
        u8,
        0x7fc0_0000u32,
        _mm256_mmask_i32gather_ps,
        _mm256_mask_i32scatter_ps
    );
    check_indexed!(
        __m256d,
        __m128i,
        u64,
        f64,
        i32,
        4,
        4,
        4,
        4,
        u8,
        0x7ff8_0000_0000_0000u64,
        _mm256_mmask_i32gather_pd,
        _mm256_mask_i32scatter_pd
    );
    check_indexed!(
        __m128i,
        __m256i,
        u32,
        i32,
        i64,
        4,
        4,
        4,
        2,
        u8,
        0x5ea0_7000u32,
        _mm256_mmask_i64gather_epi32,
        _mm256_mask_i64scatter_epi32
    );
    check_indexed!(
        __m256i,
        __m256i,
        u64,
        i64,
        i64,
        4,
        4,
        4,
        8,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm256_mmask_i64gather_epi64,
        _mm256_mask_i64scatter_epi64
    );
    check_indexed!(
        __m128,
        __m256i,
        u32,
        f32,
        i64,
        4,
        4,
        4,
        2,
        u8,
        0x7fc0_0000u32,
        _mm256_mmask_i64gather_ps,
        _mm256_mask_i64scatter_ps
    );
    check_indexed!(
        __m256d,
        __m256i,
        u64,
        f64,
        i64,
        4,
        4,
        4,
        8,
        u8,
        0x7ff8_0000_0000_0000u64,
        _mm256_mmask_i64gather_pd,
        _mm256_mask_i64scatter_pd
    );
}

#[target_feature(enable = "avx512f")]
unsafe fn verify_512() {
    check_indexed!(
        __m512i,
        __m512i,
        u32,
        i32,
        i32,
        16,
        16,
        16,
        1,
        u16,
        0x5ea0_7000u32,
        _mm512_mask_i32gather_epi32,
        _mm512_mask_i32scatter_epi32
    );
    check_indexed!(
        __m512i,
        __m256i,
        u64,
        i64,
        i32,
        8,
        8,
        8,
        4,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm512_mask_i32gather_epi64,
        _mm512_mask_i32scatter_epi64
    );
    check_indexed!(
        __m512,
        __m512i,
        u32,
        f32,
        i32,
        16,
        16,
        16,
        1,
        u16,
        0x7fc0_0000u32,
        _mm512_mask_i32gather_ps,
        _mm512_mask_i32scatter_ps
    );
    check_indexed!(
        __m512d,
        __m256i,
        u64,
        f64,
        i32,
        8,
        8,
        8,
        4,
        u8,
        0x7ff8_0000_0000_0000u64,
        _mm512_mask_i32gather_pd,
        _mm512_mask_i32scatter_pd
    );
    check_indexed!(
        __m256i,
        __m512i,
        u32,
        i32,
        i64,
        8,
        8,
        8,
        2,
        u8,
        0x5ea0_7000u32,
        _mm512_mask_i64gather_epi32,
        _mm512_mask_i64scatter_epi32
    );
    check_indexed!(
        __m512i,
        __m512i,
        u64,
        i64,
        i64,
        8,
        8,
        8,
        8,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm512_mask_i64gather_epi64,
        _mm512_mask_i64scatter_epi64
    );
    check_indexed!(
        __m256,
        __m512i,
        u32,
        f32,
        i64,
        8,
        8,
        8,
        2,
        u8,
        0x7fc0_0000u32,
        _mm512_mask_i64gather_ps,
        _mm512_mask_i64scatter_ps
    );
    check_indexed!(
        __m512d,
        __m512i,
        u64,
        f64,
        i64,
        8,
        8,
        8,
        8,
        u8,
        0x7ff8_0000_0000_0000u64,
        _mm512_mask_i64gather_pd,
        _mm512_mask_i64scatter_pd
    );
}

fn main() {
    unsafe {
        verify_128();
        verify_256();
        verify_512();
    }
    println!("48 masked gathers and scatters matched every lane and exact memory footprint");
}
