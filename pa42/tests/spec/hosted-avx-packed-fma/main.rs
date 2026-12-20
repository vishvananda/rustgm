use std::arch::{asm, x86_64::__m256};
use std::mem::transmute;

#[target_feature(enable = "avx,fma")]
fn calculate() -> [f32; 8] {
    // VFMADD213PS multiplies the old destination by the second input,
    // then adds the third input to each lane.
    let mut x: __m256 = unsafe { transmute([1.0_f32, 2., 3., 4., 5., 6., 7., 8.]) };
    let y: __m256 = unsafe { transmute([3.0_f32; 8]) };
    let z: __m256 = unsafe { transmute([2.0_f32; 8]) };
    unsafe {
        asm!(
            "vfmadd213ps ymm1, ymm2, ymm3",
            inout("ymm1") x, in("ymm2") y, in("ymm3") z,
            options(nomem, nostack, preserves_flags)
        );
        transmute(x)
    }
}
fn main() {
    let out = unsafe { calculate() };
    assert_eq!(out, [5., 8., 11., 14., 17., 20., 23., 26.]);
    println!("eight packed products");
}
