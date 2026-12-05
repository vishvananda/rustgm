use crate::arch::asm;

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

impl Clone for i32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for i32 {}

impl Clone for usize {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for usize {}

const BASE: i32 = 0xffff_fffd_u32 as i32;

const fn bias(value: i32) -> i32 {
    value
}

fn adjusted<const EXTRA: i32>(mut value: i32) -> i32 {
    unsafe {
        asm!(
            "addl ${bias}, {value:e}",
            "addl ${extra}, {value:e}",
            value = inout(reg) value,
            bias = const bias(BASE),
            extra = const EXTRA,
            options(att_syntax, nomem, nostack),
        );
    }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_operands(value: i32) -> i32 {
    adjusted::<5>(value)
}

#[unsafe(no_mangle)]
pub static mut rg_asm_static: i32 = 40;

#[unsafe(no_mangle)]
pub extern "C" fn rg_read_static() -> i32 {
    let value: i32;
    unsafe {
        asm!(
            "mov {value:e}, dword ptr [rip + {target}]",
            value = lateout(reg) value,
            target = sym rg_asm_static,
            options(nostack, readonly, preserves_flags),
        );
    }
    value
}

unsafe extern "C" {
    fn rg_asm_target();
    fn rg_observe_operands();
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_symbol_address() -> usize {
    let address: usize;
    unsafe {
        asm!(
            "leaq {target}(%rip), {address}",
            address = lateout(reg) address,
            target = sym rg_asm_target,
            options(att_syntax, nomem, nostack, preserves_flags),
        );
    }
    address
}

fn main() {
    unsafe { rg_observe_operands() }
}
