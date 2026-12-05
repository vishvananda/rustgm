use crate::arch::asm;

impl Clone for u128 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u128 {}

#[unsafe(no_mangle)]
pub extern "C" fn rg_swap_128(mut value: u128) -> u128 {
    unsafe {
        asm!("pshufd {value}, {value}, 0x4e", value = inout(xmm_reg) value,
             options(nomem, nostack, preserves_flags));
    }
    value
}

unsafe extern "C" {
    fn rg_observe_wide();
}

fn main() {
    unsafe { rg_observe_wide() }
}
