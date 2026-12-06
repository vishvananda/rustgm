use std::arch::x86_64::{
    _addcarry_u32, _addcarry_u64, _addcarryx_u32, _addcarryx_u64, _subborrow_u32, _subborrow_u64,
};

#[inline(never)]
fn check_baseline(narrow: u32, wide: u64, nonzero: u8) {
    let mut out32 = 0;
    let flag32 = _addcarry_u32(0, narrow, 1, &mut out32);
    assert_eq!((flag32, out32), (1, 0));
    assert_eq!(_subborrow_u32(flag32, out32, 0, &mut out32), 1);
    assert_eq!(out32, narrow);
    assert_eq!(_addcarry_u32(nonzero, 7, 4, &mut out32), 0);
    assert_eq!(out32, 12);
    assert_eq!(_subborrow_u32(0, 7, 4, &mut out32), 0);
    assert_eq!(out32, 3);

    let mut out64 = 0;
    assert_eq!(_addcarry_u64(flag32, wide, 1, &mut out64), 1);
    assert_eq!(out64, 1);
    assert_eq!(_subborrow_u64(nonzero, out64, 1, &mut out64), 1);
    assert_eq!(out64, wide);
    assert_eq!(_addcarry_u64(0, 0x1_0000_0000, 1, &mut out64), 0);
    assert_eq!(out64, 0x1_0000_0001);
    assert_eq!(_subborrow_u64(0, out64, 2, &mut out64), 0);
    assert_eq!(out64, 0xffff_ffff);
}

#[target_feature(enable = "adx")]
#[inline(never)]
fn check_adx(narrow: u32, wide: u64, carry: u8) {
    let mut out32 = 0;
    assert_eq!(_addcarryx_u32(carry, narrow, 0, &mut out32), 1);
    assert_eq!(out32, 0);
    let mut out64 = 0;
    assert_eq!(_addcarryx_u64(carry, wide, 1, &mut out64), 1);
    assert_eq!(out64, 1);
}

fn main() {
    check_baseline(u32::MAX, u64::MAX, 2);
    unsafe { check_adx(u32::MAX, u64::MAX, 1) };
    println!("x86 carry and borrow results agree at both register widths");
}
