use std::arch::x86_64::*;
use std::mem::transmute;

macro_rules! convert {
    ($op:path, $mask:expr, $from:expr, $expect:expr) => {{
        let old = transmute([0x7e05u16; 8]);
        let result: [u16; 8] = transmute($op(old, $mask, transmute($from)));
        assert_eq!(result, $expect);
    }};
}

#[target_feature(enable = "avx512f,avx512vl,avx512fp16")]
unsafe fn convert_lanes() {
    unsafe {
        convert!(
            _mm_mask_cvtepi32_ph,
            0xf5,
            [-2i32, 11, 3, 21],
            [0xc000, 0x7e05, 0x4200, 0x7e05, 0, 0, 0, 0]
        );
        convert!(
            _mm_mask_cvtepu32_ph,
            0xfa,
            [20u32, 2, 22, u32::MAX],
            [0x7e05, 0x4000, 0x7e05, 0x7c00, 0, 0, 0, 0]
        );
        convert!(
            _mm_mask_cvtepi64_ph,
            0xfd,
            [-3i64, 11],
            [0xc200, 0x7e05, 0, 0, 0, 0, 0, 0]
        );
        convert!(
            _mm_mask_cvtepu64_ph,
            0xfe,
            [11u64, u64::MAX],
            [0x7e05, 0x7c00, 0, 0, 0, 0, 0, 0]
        );
        convert!(
            _mm256_mask_cvtepi64_ph,
            0xf5,
            [-4i64, 11, 4, 21],
            [0xc400, 0x7e05, 0x4400, 0x7e05, 0, 0, 0, 0]
        );
        convert!(
            _mm256_mask_cvtepu64_ph,
            0xfa,
            [20u64, 2, 22, u64::MAX],
            [0x7e05, 0x4000, 0x7e05, 0x7c00, 0, 0, 0, 0]
        );
    }
}

fn main() {
    unsafe { convert_lanes() }
    println!("narrow integer-to-half conversions preserve mask lanes and clear padding");
}
