use std::{arch::x86_64::*, mem::transmute};

#[target_feature(enable = "sse2")]
fn legacy() {
    unsafe {
        let a_bits = [0x7fc01234u32, 0x40600000, 0x80000000, 0x40e00000];
        let b_bits = [0x40000000u32, 0x7fc05678, 0, 0xbf800000];
        let a = transmute::<_, __m128>(a_bits);
        let b = transmute::<_, __m128>(b_bits);
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_min_ps(a, b)),
            [b_bits[0], b_bits[1], b_bits[2], b_bits[3]]
        );
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_max_ps(a, b)),
            [b_bits[0], b_bits[1], b_bits[2], a_bits[3]]
        );
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_min_ss(a, b)),
            [b_bits[0], a_bits[1], a_bits[2], a_bits[3]]
        );
        assert_eq!(
            transmute::<_, [u32; 4]>(_mm_max_ss(b, a)),
            [a_bits[0], b_bits[1], b_bits[2], b_bits[3]]
        );

        let c_bits = [0x7ff8000000123456u64, 0x8000000000000000];
        let d_bits = [0x4000000000000000u64, 0];
        let c = transmute::<_, __m128d>(c_bits);
        let d = transmute::<_, __m128d>(d_bits);
        assert_eq!(transmute::<_, [u64; 2]>(_mm_min_pd(c, d)), d_bits);
        assert_eq!(transmute::<_, [u64; 2]>(_mm_max_pd(d, c)), c_bits);
        assert_eq!(
            transmute::<_, [u64; 2]>(_mm_min_sd(c, d)),
            [d_bits[0], c_bits[1]]
        );
        assert_eq!(
            transmute::<_, [u64; 2]>(_mm_max_sd(d, c)),
            [c_bits[0], d_bits[1]]
        );
    }
}

#[target_feature(enable = "avx")]
fn wide() {
    unsafe {
        let nan_a = 0x7fc01234;
        let nan_b = 0x7fc05678;
        let a = transmute::<_, __m256>([
            nan_a,
            0x40600000,
            0x80000000,
            0x40e00000,
            0xbf800000,
            0,
            nan_a,
            0x3f800000u32,
        ]);
        let b = transmute::<_, __m256>([
            0x40000000,
            nan_b,
            0,
            0xbf800000,
            0x40e00000,
            0x80000000,
            nan_b,
            0x3f800000u32,
        ]);
        assert_eq!(
            transmute::<_, [u32; 8]>(_mm256_min_ps(a, b)),
            [
                0x40000000, nan_b, 0, 0xbf800000, 0xbf800000, 0x80000000, nan_b, 0x3f800000
            ]
        );
        assert_eq!(
            transmute::<_, [u32; 8]>(_mm256_max_ps(a, b)),
            [
                0x40000000, nan_b, 0, 0x40e00000, 0x40e00000, 0x80000000, nan_b, 0x3f800000
            ]
        );

        let a_bits = [
            0x7ff8000000123456u64,
            0x8000000000000000,
            0x3ff0000000000000,
            0xc010000000000000,
        ];
        let b_bits = [
            0x4000000000000000u64,
            0,
            0x4008000000000000,
            0xc000000000000000,
        ];
        let a = transmute::<_, __m256d>(a_bits);
        let b = transmute::<_, __m256d>(b_bits);
        assert_eq!(
            transmute::<_, [u64; 4]>(_mm256_min_pd(a, b)),
            [b_bits[0], b_bits[1], a_bits[2], a_bits[3]]
        );
        assert_eq!(transmute::<_, [u64; 4]>(_mm256_max_pd(a, b)), b_bits);
    }
}

fn main() {
    unsafe {
        legacy();
        wide();
    }
    println!("12 SSE and AVX extrema");
}
