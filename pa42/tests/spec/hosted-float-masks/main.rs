#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

#[target_feature(enable = "avx512f,avx512vl,avx512dq")]
fn check_single() {
    let group = [0_u32, 0x8000_0000, 0x7f80_0000, 0x7fc0_0001];
    let a = unsafe { transmute::<[u32; 4], __m128>(black_box(group)) };
    let b = unsafe { transmute::<[[u32; 4]; 2], __m256>(black_box([group; 2])) };
    let c = unsafe { transmute::<[[u32; 4]; 4], __m512>(black_box([group; 4])) };
    assert_eq!(_mm_mask_cmp_ps_mask::<3>(0xff, a, a), 0x08);
    assert_eq!(_mm256_mask_cmp_ps_mask::<3>(0x7f, b, b), 0x08);
    assert_eq!(_mm512_mask_cmp_ps_mask::<3>(0xf0ff, c, c), 0x8088);
    assert_eq!(_mm_fpclass_ps_mask::<0x0d>(a), 0x0e);
    assert_eq!(_mm256_fpclass_ps_mask::<0x0d>(b), 0xee);
    assert_eq!(_mm512_fpclass_ps_mask::<0x0d>(c), 0xeeee);

    let nan = unsafe { transmute::<[u32; 4], __m128>(black_box([group[3], 0, 0, 0])) };
    assert_eq!(_mm_mask_cmp_ss_mask::<3>(0xff, nan, a), 1);
    assert_eq!(_mm_mask_cmp_ss_mask::<3>(0xfe, nan, a), 0);
    assert_eq!(_mm_mask_fpclass_ss_mask::<0x01>(0xff, nan), 1);
    assert_eq!(_mm_mask_fpclass_ss_mask::<0x01>(0xfe, nan), 0);

    unsafe {
        let original = _mm_getcsr();
        let clear = (original | 0x80) & !0x3f;
        _mm_setcsr(clear);
        let regular = black_box(_mm512_cmp_ps_mask::<16>(c, c));
        let invalid = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        let quiet = black_box(_mm512_cmp_round_ps_mask::<16, 8>(c, c));
        let wide_sae = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        let scalar = black_box(_mm_cmp_round_ss_mask::<16, 8>(nan, a));
        let scalar_sae = _mm_getcsr() & 1;
        _mm_setcsr(original);
        assert_eq!([regular, quiet, u16::from(scalar)], [0x7777, 0x7777, 0]);
        assert_eq!([invalid, wide_sae, scalar_sae], [1, 0, 0]);
    }
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq")]
fn check_double() {
    let group = [0x7ff8_0000_0000_0001_u64, 0x7ff0_0000_0000_0000];
    let a = unsafe { transmute::<[u64; 2], __m128d>(black_box(group)) };
    let b = unsafe { transmute::<[[u64; 2]; 2], __m256d>(black_box([group; 2])) };
    let c = unsafe { transmute::<[[u64; 2]; 4], __m512d>(black_box([group; 4])) };
    assert_eq!(_mm_mask_cmp_pd_mask::<3>(0xff, a, a), 0x01);
    assert_eq!(_mm256_mask_cmp_pd_mask::<3>(0xfb, b, b), 0x01);
    assert_eq!(_mm512_mask_cmp_pd_mask::<3>(0xfb, c, c), 0x51);
    assert_eq!(_mm_fpclass_pd_mask::<0x08>(a), 0x02);
    assert_eq!(_mm256_fpclass_pd_mask::<0x08>(b), 0x0a);
    assert_eq!(_mm512_fpclass_pd_mask::<0x08>(c), 0xaa);
    assert_eq!(_mm_mask_cmp_sd_mask::<3>(0xff, a, a), 0x01);
    assert_eq!(_mm_mask_cmp_sd_mask::<3>(0x80, a, a), 0);
    assert_eq!(_mm_mask_fpclass_sd_mask::<0x01>(0xff, a), 1);
    assert_eq!(_mm_mask_fpclass_sd_mask::<0x01>(0xfe, a), 0);
    assert_eq!(_mm512_cmp_round_pd_mask::<16, 8>(c, c), 0xaa);
    assert_eq!(_mm_cmp_round_sd_mask::<16, 8>(a, a), 0);
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq")]
fn check_denormal_control() {
    let single = unsafe { transmute::<[u32; 4], __m128>(black_box([1, 0, 0, 0])) };
    let double = unsafe { transmute::<[u64; 2], __m128d>(black_box([1, 0])) };
    let packed = unsafe { transmute::<[u32; 16], __m512>(black_box([1; 16])) };
    let zero = unsafe { transmute::<[u32; 16], __m512>(black_box([0; 16])) };

    unsafe {
        let original = _mm_getcsr();
        let gradual = (original | 0x1f80) & !0x7f;
        _mm_setcsr(gradual);
        let denorm_single = _mm_fpclass_ss_mask::<0x20>(black_box(single));
        let denorm_double = _mm_fpclass_sd_mask::<0x20>(black_box(double));
        let different = _mm512_cmp_round_ps_mask::<0, 8>(black_box(packed), zero);
        _mm_setcsr(gradual | 0x40);
        let zero_single = _mm_fpclass_ss_mask::<0x20>(black_box(single));
        let zero_double = _mm_fpclass_sd_mask::<0x20>(black_box(double));
        let equal = _mm512_cmp_round_ps_mask::<0, 8>(black_box(packed), zero);
        _mm_setcsr(original);
        assert_eq!(
            [denorm_single, denorm_double, zero_single, zero_double],
            [1, 1, 0, 0]
        );
        assert_eq!([different, equal], [0, 0xffff]);
    }
}

fn main() {
    unsafe {
        check_single();
        check_double();
        check_denormal_control();
    }
    println!("single and double comparisons retained their masks and MXCSR");
}
