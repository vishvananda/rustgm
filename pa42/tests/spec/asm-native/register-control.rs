use crate::arch::asm;

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

macro_rules! scalar_copy {
    ($scalar:ty) => {
        impl Clone for $scalar {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl Copy for $scalar {}
    };
}
scalar_copy!(u16);
scalar_copy!(u32);
scalar_copy!(u64);

#[unsafe(no_mangle)]
pub extern "C" fn rg_word(mut value: u16) -> u16 {
    unsafe { asm!("add {value:x}, 3", value = inout(reg) value, options(nomem, nostack)); }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fixed_word(mut value: u16) -> u16 {
    unsafe { asm!("add r8w, 5", inout("r8w") value, options(nomem, nostack)); }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_low(mut value: u32) -> u32 {
    unsafe { asm!("add {value:l}, 3", value = inout(reg) value, options(nomem, nostack)); }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_high(mut value: u64) -> u64 {
    unsafe { asm!("add {value:h}, 3", value = inout(reg_abcd) value, options(nomem, nostack)); }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_default(value: u16) -> u16 {
    let result: u64;
    unsafe { asm!("mov rcx, {value}", value = in(reg) value, lateout("rcx") result, options(nomem, nostack)); }
    result as u16
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_sse_scalar(mut value: f32) -> f32 {
    unsafe { asm!("addss {value:x}, {value:x}", value = inout(xmm_reg) value, options(nomem, nostack)); }
    value
}

unsafe extern "C" {
    fn rg_observe_registers();
}

fn main() {
    unsafe { rg_observe_registers() }
}
