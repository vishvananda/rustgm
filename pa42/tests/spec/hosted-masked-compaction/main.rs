use std::{arch::x86_64::*, mem::transmute, ptr};

macro_rules! check_compaction {
    (
        $vector:ty, $bits:ty, $lane:ty, $lanes:literal, $mask:ty, $seed:expr,
        $compress:ident, $compress_zero:ident, $store:ident,
        $expand:ident, $expand_zero:ident, $load:ident, $load_zero:ident
    ) => {{
        let mask = 0xbb83_0107_a5aa_fff5u64 as $mask;
        let mut input = [0 as $bits; $lanes];
        let mut passthrough = input;
        for index in 0..$lanes {
            input[index] = (index as $bits) ^ $seed;
            passthrough[index] = !input[index];
        }
        // Keep negative zero and the NaN payloads as integer bits.
        input[0] = (1 as $bits) << (<$bits>::BITS - 1);
        let mut compressed = passthrough;
        let mut expanded = passthrough;
        let mut compressed_zero = [0 as $bits; $lanes];
        let mut expanded_zero = [0 as $bits; $lanes];
        let sentinel = 0x51 as $bits;
        let mut destination = [sentinel; $lanes + 2];
        let mut expected_store = destination;
        let mut dense_index = 0;
        for sparse_index in 0..$lanes {
            if (u64::from(mask) >> sparse_index) & 1 != 0 {
                compressed[dense_index] = input[sparse_index];
                compressed_zero[dense_index] = input[sparse_index];
                expanded[sparse_index] = input[dense_index];
                expanded_zero[sparse_index] = input[dense_index];
                expected_store[dense_index + 1] = input[sparse_index];
                dense_index += 1;
            }
        }
        unsafe {
            let data = transmute::<[$bits; $lanes], $vector>(input);
            let merge = transmute::<[$bits; $lanes], $vector>(passthrough);
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>($compress(merge, mask, data)),
                compressed
            );
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>($compress_zero(mask, data)),
                compressed_zero
            );
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>($expand(merge, mask, data)),
                expanded
            );
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>($expand_zero(mask, data)),
                expanded_zero
            );
            $store(destination.as_mut_ptr().add(1).cast::<$lane>(), mask, data);
            assert_eq!(destination, expected_store);
            let dense = input.as_ptr().cast::<$lane>();
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>($load(merge, mask, dense)),
                expanded
            );
            assert_eq!(
                transmute::<$vector, [$bits; $lanes]>($load_zero(mask, dense)),
                expanded_zero
            );
        }
    }};
}

#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi2")]
unsafe fn verify() {
    check_compaction!(
        __m128i,
        u8,
        i8,
        16,
        u16,
        0x52u8,
        _mm_mask_compress_epi8,
        _mm_maskz_compress_epi8,
        _mm_mask_compressstoreu_epi8,
        _mm_mask_expand_epi8,
        _mm_maskz_expand_epi8,
        _mm_mask_expandloadu_epi8,
        _mm_maskz_expandloadu_epi8
    );
    check_compaction!(
        __m128i,
        u16,
        i16,
        8,
        u8,
        0x5ea0u16,
        _mm_mask_compress_epi16,
        _mm_maskz_compress_epi16,
        _mm_mask_compressstoreu_epi16,
        _mm_mask_expand_epi16,
        _mm_maskz_expand_epi16,
        _mm_mask_expandloadu_epi16,
        _mm_maskz_expandloadu_epi16
    );
    check_compaction!(
        __m128i,
        u32,
        i32,
        4,
        u8,
        0x5ea0_7080u32,
        _mm_mask_compress_epi32,
        _mm_maskz_compress_epi32,
        _mm_mask_compressstoreu_epi32,
        _mm_mask_expand_epi32,
        _mm_maskz_expand_epi32,
        _mm_mask_expandloadu_epi32,
        _mm_maskz_expandloadu_epi32
    );
    check_compaction!(
        __m128i,
        u64,
        i64,
        2,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm_mask_compress_epi64,
        _mm_maskz_compress_epi64,
        _mm_mask_compressstoreu_epi64,
        _mm_mask_expand_epi64,
        _mm_maskz_expand_epi64,
        _mm_mask_expandloadu_epi64,
        _mm_maskz_expandloadu_epi64
    );
    check_compaction!(
        __m128,
        u32,
        f32,
        4,
        u8,
        0x7f80_0000u32,
        _mm_mask_compress_ps,
        _mm_maskz_compress_ps,
        _mm_mask_compressstoreu_ps,
        _mm_mask_expand_ps,
        _mm_maskz_expand_ps,
        _mm_mask_expandloadu_ps,
        _mm_maskz_expandloadu_ps
    );
    check_compaction!(
        __m128d,
        u64,
        f64,
        2,
        u8,
        0x7ff0_0000_0000_0000u64,
        _mm_mask_compress_pd,
        _mm_maskz_compress_pd,
        _mm_mask_compressstoreu_pd,
        _mm_mask_expand_pd,
        _mm_maskz_expand_pd,
        _mm_mask_expandloadu_pd,
        _mm_maskz_expandloadu_pd
    );
    check_compaction!(
        __m256i,
        u8,
        i8,
        32,
        u32,
        0x52u8,
        _mm256_mask_compress_epi8,
        _mm256_maskz_compress_epi8,
        _mm256_mask_compressstoreu_epi8,
        _mm256_mask_expand_epi8,
        _mm256_maskz_expand_epi8,
        _mm256_mask_expandloadu_epi8,
        _mm256_maskz_expandloadu_epi8
    );
    check_compaction!(
        __m256i,
        u16,
        i16,
        16,
        u16,
        0x5ea0u16,
        _mm256_mask_compress_epi16,
        _mm256_maskz_compress_epi16,
        _mm256_mask_compressstoreu_epi16,
        _mm256_mask_expand_epi16,
        _mm256_maskz_expand_epi16,
        _mm256_mask_expandloadu_epi16,
        _mm256_maskz_expandloadu_epi16
    );
    check_compaction!(
        __m256i,
        u32,
        i32,
        8,
        u8,
        0x5ea0_7080u32,
        _mm256_mask_compress_epi32,
        _mm256_maskz_compress_epi32,
        _mm256_mask_compressstoreu_epi32,
        _mm256_mask_expand_epi32,
        _mm256_maskz_expand_epi32,
        _mm256_mask_expandloadu_epi32,
        _mm256_maskz_expandloadu_epi32
    );
    check_compaction!(
        __m256i,
        u64,
        i64,
        4,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm256_mask_compress_epi64,
        _mm256_maskz_compress_epi64,
        _mm256_mask_compressstoreu_epi64,
        _mm256_mask_expand_epi64,
        _mm256_maskz_expand_epi64,
        _mm256_mask_expandloadu_epi64,
        _mm256_maskz_expandloadu_epi64
    );
    check_compaction!(
        __m256,
        u32,
        f32,
        8,
        u8,
        0x7f80_0000u32,
        _mm256_mask_compress_ps,
        _mm256_maskz_compress_ps,
        _mm256_mask_compressstoreu_ps,
        _mm256_mask_expand_ps,
        _mm256_maskz_expand_ps,
        _mm256_mask_expandloadu_ps,
        _mm256_maskz_expandloadu_ps
    );
    check_compaction!(
        __m256d,
        u64,
        f64,
        4,
        u8,
        0x7ff0_0000_0000_0000u64,
        _mm256_mask_compress_pd,
        _mm256_maskz_compress_pd,
        _mm256_mask_compressstoreu_pd,
        _mm256_mask_expand_pd,
        _mm256_maskz_expand_pd,
        _mm256_mask_expandloadu_pd,
        _mm256_maskz_expandloadu_pd
    );
    check_compaction!(
        __m512i,
        u8,
        i8,
        64,
        u64,
        0x52u8,
        _mm512_mask_compress_epi8,
        _mm512_maskz_compress_epi8,
        _mm512_mask_compressstoreu_epi8,
        _mm512_mask_expand_epi8,
        _mm512_maskz_expand_epi8,
        _mm512_mask_expandloadu_epi8,
        _mm512_maskz_expandloadu_epi8
    );
    check_compaction!(
        __m512i,
        u16,
        i16,
        32,
        u32,
        0x5ea0u16,
        _mm512_mask_compress_epi16,
        _mm512_maskz_compress_epi16,
        _mm512_mask_compressstoreu_epi16,
        _mm512_mask_expand_epi16,
        _mm512_maskz_expand_epi16,
        _mm512_mask_expandloadu_epi16,
        _mm512_maskz_expandloadu_epi16
    );
    check_compaction!(
        __m512i,
        u32,
        i32,
        16,
        u16,
        0x5ea0_7080u32,
        _mm512_mask_compress_epi32,
        _mm512_maskz_compress_epi32,
        _mm512_mask_compressstoreu_epi32,
        _mm512_mask_expand_epi32,
        _mm512_maskz_expand_epi32,
        _mm512_mask_expandloadu_epi32,
        _mm512_maskz_expandloadu_epi32
    );
    check_compaction!(
        __m512i,
        u64,
        i64,
        8,
        u8,
        0x5ea0_7080_1234_0000u64,
        _mm512_mask_compress_epi64,
        _mm512_maskz_compress_epi64,
        _mm512_mask_compressstoreu_epi64,
        _mm512_mask_expand_epi64,
        _mm512_maskz_expand_epi64,
        _mm512_mask_expandloadu_epi64,
        _mm512_maskz_expandloadu_epi64
    );
    check_compaction!(
        __m512,
        u32,
        f32,
        16,
        u16,
        0x7f80_0000u32,
        _mm512_mask_compress_ps,
        _mm512_maskz_compress_ps,
        _mm512_mask_compressstoreu_ps,
        _mm512_mask_expand_ps,
        _mm512_maskz_expand_ps,
        _mm512_mask_expandloadu_ps,
        _mm512_maskz_expandloadu_ps
    );
    check_compaction!(
        __m512d,
        u64,
        f64,
        8,
        u8,
        0x7ff0_0000_0000_0000u64,
        _mm512_mask_compress_pd,
        _mm512_maskz_compress_pd,
        _mm512_mask_compressstoreu_pd,
        _mm512_mask_expand_pd,
        _mm512_maskz_expand_pd,
        _mm512_mask_expandloadu_pd,
        _mm512_maskz_expandloadu_pd
    );
}

#[inline(never)]
#[target_feature(enable = "avx512f")]
unsafe fn empty_mask(mask: u8) {
    // Masked-off memory operands must make no access.
    let loaded = unsafe { _mm512_maskz_expandloadu_epi64(mask, ptr::null()) };
    unsafe {
        _mm512_mask_compressstoreu_epi64(ptr::null_mut(), mask, loaded);
        assert_eq!(transmute::<__m512i, [u64; 8]>(loaded), [0; 8]);
    }
}

fn main() {
    assert!(std::is_x86_feature_detected!("avx512vbmi2"));
    unsafe {
        verify();
        empty_mask(0);
    }
    println!("masked compression and expansion preserved every lane and exact memory span");
}
