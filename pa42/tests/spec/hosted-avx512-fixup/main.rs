use std::arch::x86_64::*;
use std::mem::transmute;

macro_rules! packed {
    ($merge:path, $zero:path, $n:literal, $int:ty, $float:ty, $negzero:expr, $old:expr) => {{
        let a: [$float; $n] = [-2.0; $n];
        let b: [$float; $n] = [-3.0; $n];
        let table: [$int; $n] = [0x77777777; $n];
        let mut expected_merge = [$old; $n];
        let mut expected_zero = [0; $n];
        expected_merge[0] = $negzero;
        expected_zero[0] = $negzero;
        let m: [$int; $n] = transmute($merge(transmute(a), 1, transmute(b), transmute(table)));
        let z: [$int; $n] = transmute($zero(1, transmute(a), transmute(b), transmute(table)));
        assert_eq!(m, expected_merge);
        assert_eq!(z, expected_zero);
    }};
}

#[target_feature(enable = "avx512f,avx512vl")]
unsafe fn fixup() {
    unsafe {
        packed!(
            _mm_mask_fixupimm_ps::<0>,
            _mm_maskz_fixupimm_ps::<0>,
            4,
            u32,
            f32,
            0x80000000,
            0xc0000000
        );
        packed!(
            _mm256_mask_fixupimm_ps::<0>,
            _mm256_maskz_fixupimm_ps::<0>,
            8,
            u32,
            f32,
            0x80000000,
            0xc0000000
        );
        packed!(
            _mm512_mask_fixupimm_round_ps::<0, 8>,
            _mm512_maskz_fixupimm_round_ps::<0, 8>,
            16,
            u32,
            f32,
            0x80000000,
            0xc0000000
        );
        packed!(
            _mm_mask_fixupimm_pd::<0>,
            _mm_maskz_fixupimm_pd::<0>,
            2,
            u64,
            f64,
            0x8000000000000000,
            0xc000000000000000
        );
        packed!(
            _mm256_mask_fixupimm_pd::<0>,
            _mm256_maskz_fixupimm_pd::<0>,
            4,
            u64,
            f64,
            0x8000000000000000,
            0xc000000000000000
        );
        packed!(
            _mm512_mask_fixupimm_round_pd::<0, 8>,
            _mm512_maskz_fixupimm_round_pd::<0, 8>,
            8,
            u64,
            f64,
            0x8000000000000000,
            0xc000000000000000
        );

        let a = transmute([-2.0f32, 11.0, 12.0, 13.0]);
        let b = transmute([-3.0f32, 3.0, 4.0, 5.0]);
        let c = transmute([0x77777777u32; 4]);
        let m: [u32; 4] = transmute(_mm_mask_fixupimm_round_ss::<0, 8>(a, 0xfe, b, c));
        let z: [u32; 4] = transmute(_mm_maskz_fixupimm_ss::<0>(0xff, a, b, c));
        assert_eq!(m, [0xc0000000, 0x40400000, 0x40800000, 0x40a00000]);
        assert_eq!(z, [0x80000000, 0x40400000, 0x40800000, 0x40a00000]);

        let a = transmute([-2.0f64, 11.0]);
        let b = transmute([-3.0f64, 3.0]);
        let c = transmute([0x77777777u64; 2]);
        let m: [u64; 2] = transmute(_mm_mask_fixupimm_round_sd::<0, 8>(a, 0xff, b, c));
        let z: [u64; 2] = transmute(_mm_maskz_fixupimm_sd::<0>(0xfe, a, b, c));
        assert_eq!(m, [0x8000000000000000, 0x4008000000000000]);
        assert_eq!(z, [0, 0x4008000000000000]);
    }
}

#[target_feature(enable = "avx512f,avx512dq,avx512vl")]
unsafe fn convert_quadwords() {
    unsafe {
        let merge = transmute([0x7fc00123u32; 4]);
        let a = transmute([i64::MIN, -2]);
        let b = transmute([u64::MAX, 2]);
        let signed: [u32; 4] = transmute(_mm_mask_cvtepi64_ps(merge, 0xfe, a));
        let unsigned: [u32; 4] = transmute(_mm_mask_cvtepu64_ps(merge, 0xfd, b));
        assert_eq!(signed, [0x7fc00123, 0xc0000000, 0, 0]);
        assert_eq!(unsigned, [0x5f800000, 0x7fc00123, 0, 0]);
    }
}

fn main() {
    unsafe {
        fixup();
        convert_quadwords();
    }
    println!("floating fixups and narrow quadword conversions preserve active and inactive lanes");
}
