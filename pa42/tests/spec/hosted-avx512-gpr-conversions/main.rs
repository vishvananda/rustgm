use std::arch::x86_64::*;
use std::mem::transmute;

macro_rules! transfer {
    ($op:path, $upper:expr, $value:expr, $expected:expr, $ty:ty) => {{
        let result: $ty = transmute($op(transmute($upper), $value));
        assert_eq!(result, $expected);
    }};
}

#[target_feature(enable = "avx512f")]
unsafe fn ss() {
    unsafe {
        let source = transmute([0xbfc00000u32; 4]);
        assert_eq!(_mm_cvt_roundss_i32::<9>(source), -2);
        assert_eq!(_mm_cvtt_roundss_i32::<8>(source), -1);
        let source = transmute([0xbfc00000u32; 4]);
        assert_eq!(_mm_cvt_roundss_i64::<9>(source), -2);
        assert_eq!(_mm_cvtt_roundss_i64::<8>(source), -1);
        let source = transmute([0x3fc00000u32; 4]);
        assert_eq!(_mm_cvt_roundss_u32::<10>(source), 2);
        assert_eq!(_mm_cvtt_roundss_u32::<8>(source), 1);
        let source = transmute([0x3fc00000u32; 4]);
        assert_eq!(_mm_cvt_roundss_u64::<10>(source), 2);
        assert_eq!(_mm_cvtt_roundss_u64::<8>(source), 1);
        transfer!(
            _mm_cvt_roundi32_ss::<9>,
            [0x3fc00000u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            -16777217i32,
            [0xcb800001u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            [u32; 4]
        );
        transfer!(
            _mm_cvt_roundi64_ss::<9>,
            [0x3fc00000u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            -16777217i64,
            [0xcb800001u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            [u32; 4]
        );
        transfer!(
            _mm_cvt_roundu32_ss::<10>,
            [0x3fc00000u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            16777217u32,
            [0x4b800001u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            [u32; 4]
        );
        transfer!(
            _mm_cvt_roundu64_ss::<10>,
            [0x3fc00000u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            16777217u64,
            [0x4b800001u32, 0xbfc00000, 0x3fc00000, 0xbfc00000],
            [u32; 4]
        );
        assert_eq!(
            _mm_cvt_roundss_i32::<8>(transmute([0x7fc01234u32; 4])),
            i32::MIN
        );
        assert_eq!(
            _mm_cvtt_roundss_u32::<8>(transmute([0xbf800000u32; 4])),
            u32::MAX
        );
    }
}

#[target_feature(enable = "avx512f")]
unsafe fn sd() {
    unsafe {
        let source = transmute([0xbff8000000000000u64; 2]);
        assert_eq!(_mm_cvt_roundsd_i32::<9>(source), -2);
        assert_eq!(_mm_cvtt_roundsd_i32::<8>(source), -1);
        let source = transmute([0xbff8000000000000u64; 2]);
        assert_eq!(_mm_cvt_roundsd_i64::<9>(source), -2);
        assert_eq!(_mm_cvtt_roundsd_i64::<8>(source), -1);
        let source = transmute([0x3ff8000000000000u64; 2]);
        assert_eq!(_mm_cvt_roundsd_u32::<10>(source), 2);
        assert_eq!(_mm_cvtt_roundsd_u32::<8>(source), 1);
        let source = transmute([0x3ff8000000000000u64; 2]);
        assert_eq!(_mm_cvt_roundsd_u64::<10>(source), 2);
        assert_eq!(_mm_cvtt_roundsd_u64::<8>(source), 1);
        transfer!(
            _mm_cvt_roundi64_sd::<9>,
            [0x3ff8000000000000u64, 0xbff8000000000000],
            -9007199254740993i64,
            [0xc340000000000001u64, 0xbff8000000000000],
            [u64; 2]
        );
        transfer!(
            _mm_cvt_roundu64_sd::<10>,
            [0x3ff8000000000000u64, 0xbff8000000000000],
            9007199254740993u64,
            [0x4340000000000001u64, 0xbff8000000000000],
            [u64; 2]
        );
    }
}

#[target_feature(enable = "avx512fp16")]
unsafe fn sh() {
    unsafe {
        let source = transmute([0xbe00u16; 8]);
        assert_eq!(_mm_cvt_roundsh_i32::<9>(source), -2);
        assert_eq!(_mm_cvtt_roundsh_i32::<8>(source), -1);
        let source = transmute([0xbe00u16; 8]);
        assert_eq!(_mm_cvt_roundsh_i64::<9>(source), -2);
        assert_eq!(_mm_cvtt_roundsh_i64::<8>(source), -1);
        let source = transmute([0x3e00u16; 8]);
        assert_eq!(_mm_cvt_roundsh_u32::<10>(source), 2);
        assert_eq!(_mm_cvtt_roundsh_u32::<8>(source), 1);
        let source = transmute([0x3e00u16; 8]);
        assert_eq!(_mm_cvt_roundsh_u64::<10>(source), 2);
        assert_eq!(_mm_cvtt_roundsh_u64::<8>(source), 1);
        transfer!(
            _mm_cvt_roundi32_sh::<9>,
            [
                0x3e00u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            -2049i32,
            [
                0xe801u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            [u16; 8]
        );
        transfer!(
            _mm_cvt_roundi64_sh::<9>,
            [
                0x3e00u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            -2049i64,
            [
                0xe801u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            [u16; 8]
        );
        transfer!(
            _mm_cvt_roundu32_sh::<10>,
            [
                0x3e00u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            2049u32,
            [
                0x6801u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            [u16; 8]
        );
        transfer!(
            _mm_cvt_roundu64_sh::<10>,
            [
                0x3e00u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            2049u64,
            [
                0x6801u16, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00, 0x3e00, 0xbe00
            ],
            [u16; 8]
        );
    }
}

fn main() {
    unsafe {
        ss();
        sd();
        sh();
    }
    println!("scalar EVEX conversions preserve integer widths, rounding and upper lanes");
}
