extern crate self as core;

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

mod entries {
    #[rustc_builtin_macro]
    pub macro naked_asm("assembly template", $(operands,)* $(options($(option),*))?) {}

    #[rustc_builtin_macro]
    pub macro global_asm("assembly template", $(operands,)* $(options($(option),*))?) {}
}

pub mod arch {
    pub use crate::entries::naked_asm;
}
use entries::global_asm;

#[path = "probestack.rs"]
mod probe;

global_asm!(
    ".text",
    ".globl rg_probe_stack",
    ".type rg_probe_stack,@function",
    "rg_probe_stack:",
    "sub rsp, 8",
    "mov rax, rdi",
    "call {probe}",
    "add rsp, 8",
    "ret",
    ".size rg_probe_stack, . - rg_probe_stack",
    probe = sym probe::__rust_probestack,
);

unsafe extern "C" {
    fn rg_observe_stack();
}

fn main() {
    unsafe { rg_observe_stack() }
}
