#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

mod raw_entry {
    #[rustc_builtin_macro]
    pub macro global_asm("assembly template", $(operands,)* $(options($(option),*))?) {}

    #[rustc_builtin_macro]
    pub macro naked_asm("assembly template", $(operands,)* $(options($(option),*))?) {}
}

#[cfg(not(naked_only))]
use raw_entry::global_asm;
use raw_entry::naked_asm;

#[cfg(not(naked_only))]
global_asm!(
    ".text",
    ".globl rg_global_asm",
    ".type rg_global_asm, @function",
    "rg_global_asm:",
    "lea rax, [rdi + {delta}]",
    "ret",
    ".size rg_global_asm, . - rg_global_asm",
    delta = const 47,
);

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub extern "C" fn rg_naked(_value: u64) -> u64 {
    naked_asm!("lea rax, [rdi + {delta}]", "ret", delta = const 9);
}

extern "C" fn target(_value: u64) -> u64 {
    53
}

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub extern "C" fn rg_naked_tail(_value: u64) -> u64 {
    naked_asm!("jmp {target}", target = sym target);
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_naked_wrapped(value: u64) -> u64 {
    rg_naked(value)
}

unsafe extern "C" {
    fn rg_observe_module_assembly();
}

fn main() {
    unsafe { rg_observe_module_assembly() }
}
