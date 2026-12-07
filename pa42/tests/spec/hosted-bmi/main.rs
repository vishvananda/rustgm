use std::arch::x86_64::{
    _bextr_u32, _bextr_u64, _bextr2_u32, _bextr2_u64, _bzhi_u32, _bzhi_u64, _pdep_u32,
    _pdep_u64, _pext_u32, _pext_u64,
};

#[target_feature(enable = "bmi1")]
#[inline(never)]
fn check_ranges(narrow: u32, wide: u64) {
    assert_eq!(_bextr_u32(narrow, 0x108, 0x108), 0xcd);
    assert_eq!(_bextr2_u32(narrow, 0xa55a_0808), 0xcd);
    assert_eq!(_bextr_u32(narrow, 32, 1), 0);
    assert_eq!(_bextr_u64(wide, 52, 16), 0xfed);
    assert_eq!(_bextr2_u64(wide, 0xa55a_ffff_ffff_1034), 0xfed);
    assert_eq!(_bextr_u64(wide, 16, 0), 0);
}

#[target_feature(enable = "bmi2")]
#[inline(never)]
fn check_masks(narrow: u32, wide: u64, bits: u32) {
    assert_eq!(_bzhi_u32(narrow, 0x108), 0xef);
    assert_eq!(_bzhi_u32(narrow, 32), narrow);
    assert_eq!(_bzhi_u64(wide, 0x108), 0x10);
    assert_eq!(_bzhi_u64(wide, 64), wide);

    let mask32 = 0x8000_0011;
    let mask64 = 0x8000_0001_0000_0010;
    assert_eq!(_pdep_u32(bits, mask32), 0x8000_0001);
    assert_eq!(_pdep_u64(u64::from(bits), mask64), 0x8000_0000_0000_0010);
    assert_eq!(_pext_u32(narrow, mask32), 5);
    assert_eq!(_pext_u64(wide, mask64), 5);
    assert_eq!(_pdep_u64(wide, 0), 0);
    assert_eq!(_pext_u64(wide, u64::MAX), wide);
}

fn main() {
    unsafe {
        check_ranges(0x89ab_cdef, 0xfedc_ba98_7654_3210);
        check_masks(0x89ab_cdef, 0xfedc_ba98_7654_3210, 5);
    }
    println!("BMI1 and BMI2 results agree at both register widths");
}
