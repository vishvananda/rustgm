use crate::arch::asm;

#[lang = "freeze"]
pub unsafe auto trait Freeze {}

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

impl Clone for u32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u32 {}

impl Clone for u8 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u8 {}

#[unsafe(no_mangle)]
pub extern "C" fn rg_xmm_alias(mut value: f32) -> f32 {
    unsafe { asm!("addss xmm3, xmm3", inout("xmm3") value, options(nomem, nostack)); }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_bits(value: f32) -> u32 {
    let result: u32;
    unsafe {
        asm!("mov {result:e}, {value:e}", value = in(reg) value,
             result = lateout(reg) result, options(nomem, nostack, preserves_flags));
    }
    result
}

#[target_feature(enable = "avx")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_ymm_alias(mut value: f32) -> f32 {
    unsafe { asm!("vaddss xmm5, xmm5, xmm5", inout("ymm5") value, options(nomem, nostack)); }
    value
}

#[target_feature(enable = "avx512f")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_high_alias() {
    unsafe { asm!("vpxord zmm16, zmm16, zmm16", out("xmm16") _, options(nomem, nostack)); }
}

#[repr(simd)]
pub struct Wide([f32; 16]);

impl<T: Copy, const N: usize> Clone for [T; N] {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Copy, const N: usize> Copy for [T; N] {}
impl Clone for Wide {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for Wide {}

#[target_feature(enable = "avx512f")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_upper_vector_class(destination: *mut Wide) {
    let output: Wide;
    unsafe {
        asm!(
            "vpxorq {value}, {value}, {value}",
            value = out(zmm_reg) output,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
            out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
            out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            options(nomem, nostack, preserves_flags),
        );
        *destination = output;
    }
}

#[target_feature(enable = "avx512f")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_mask_alias(value: u8) -> u8 {
    let output: u8;
    unsafe { asm!("kmovw k2, k1", in("k1") value, lateout("k2") output,
                  options(nomem, nostack, preserves_flags)); }
    output
}

unsafe extern "C" {
    fn rg_observe_vector_aliases();
}

fn main() {
    unsafe { rg_observe_vector_aliases() }
}
