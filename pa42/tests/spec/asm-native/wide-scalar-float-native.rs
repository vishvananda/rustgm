use crate::arch::asm;

impl Clone for f16 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for f16 {}
impl Clone for f128 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for f128 {}

#[unsafe(no_mangle)]
pub extern "C" fn rg_half_sign(mut value: f16) -> f16 {
    unsafe {
        asm!(
            "movd {scratch:e}, {value}",
            "xor {scratch:e}, 0x8000",
            "movd {value}, {scratch:e}",
            value = inout(xmm_reg) value,
            scratch = lateout(reg) _,
            options(nomem, nostack),
        );
    }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_quad_swap(mut value: f128) -> f128 {
    unsafe {
        asm!("pshufd {value}, {value}, 0x4e", value = inout(xmm_reg) value,
             options(nomem, nostack, preserves_flags));
    }
    value
}

unsafe extern "C" {
    fn rg_half_identity(value: f16) -> f16;
    fn rg_observe_scalar_float();
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_half_roundtrip(value: f16) -> f16 {
    unsafe { rg_half_identity(rg_half_sign(value)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_quad_roundtrip(value: f128, identity: extern "C" fn(f128) -> f128) -> f128 {
    identity(rg_quad_swap(value))
}

fn main() {
    unsafe { rg_observe_scalar_float(); }
}
