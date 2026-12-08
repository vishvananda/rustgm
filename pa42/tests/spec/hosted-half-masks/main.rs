#![allow(deprecated)]

use std::{arch::x86_64::*, hint::black_box, mem::transmute};

#[target_feature(enable = "avx512fp16,avx512vl")]
fn check_half() {
    let group = [
        0x7e01_u16, 0, 0x8000, 0x7c00, 0xfc00, 0x0002, 0xbc00, 0x7c01,
    ];
    let a = unsafe { transmute::<[u16; 8], __m128h>(black_box(group)) };
    let b = unsafe { transmute::<[[u16; 8]; 2], __m256h>(black_box([group; 2])) };
    let c = unsafe { transmute::<[[u16; 8]; 4], __m512h>(black_box([group; 4])) };
    assert_eq!(_mm_mask_cmp_ph_mask::<3>(0xfe, a, a), 0x80);
    assert_eq!(_mm256_mask_cmp_ph_mask::<3>(0xfeff, b, b), 0x8081);
    assert_eq!(_mm512_mask_cmp_ph_mask::<3>(0x7fff_ffff, c, c), 0x0181_8181);
    assert_eq!(_mm_fpclass_ph_mask::<0x0d>(a), 0x0d);
    assert_eq!(_mm256_fpclass_ph_mask::<0x0d>(b), 0x0d0d);
    assert_eq!(_mm512_fpclass_ph_mask::<0x0d>(c), 0x0d0d_0d0d);
    assert_eq!(_mm_mask_cmp_sh_mask::<3>(0xff, a, a), 1);
    assert_eq!(_mm_mask_cmp_sh_mask::<3>(0xfe, a, a), 0);
    assert_eq!(_mm_mask_fpclass_sh_mask::<0x01>(0xff, a), 1);
    assert_eq!(_mm_mask_fpclass_sh_mask::<0x01>(0xfe, a), 0);

    unsafe {
        let original = _mm_getcsr();
        let clear = (original | 0x80) & !0x3f;
        _mm_setcsr(clear);
        let regular = black_box(_mm512_cmp_ph_mask::<16>(c, c));
        let invalid = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        let quiet = black_box(_mm512_cmp_round_ph_mask::<16, 8>(c, c));
        let wide_sae = _mm_getcsr() & 1;
        _mm_setcsr(clear);
        let scalar = black_box(_mm_cmp_round_sh_mask::<16, 8>(a, a));
        let scalar_sae = _mm_getcsr() & 1;
        _mm_setcsr(original);
        assert_eq!(
            [regular, quiet, u32::from(scalar)],
            [0x7e7e_7e7e, 0x7e7e_7e7e, 0]
        );
        assert_eq!([invalid, wide_sae, scalar_sae], [1, 0, 0]);
    }
}

fn main() {
    unsafe { check_half() };
    println!("half comparisons retained their masks and MXCSR");
}
