use crate::arch::asm;

#[cfg(half)]
impl Clone for f16 {
    fn clone(&self) -> Self {
        *self
    }
}

#[cfg(half)]
impl Copy for f16 {}

#[cfg(quad)]
impl Clone for f128 {
    fn clone(&self) -> Self {
        *self
    }
}

#[cfg(quad)]
impl Copy for f128 {}

#[cfg(half)]
#[unsafe(no_mangle)]
pub fn half_operand(value: f16) {
    unsafe { asm!("# {value}", value = in(xmm_reg) value); }
}

#[cfg(quad)]
#[unsafe(no_mangle)]
pub fn quad_operand(value: f128) {
    unsafe { asm!("# {value}", value = in(xmm_reg) value); }
}

fn main() {}
