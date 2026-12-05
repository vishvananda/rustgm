use crate::arch::asm;

impl Clone for u64 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u64 {}

#[unsafe(no_mangle)]
pub extern "C" fn rg_assembly_control() -> ! {
    let mut code = 38_u64;
    unsafe {
        asm!(
            #[cfg(any())]
            options(raw),
            "mov rax, 99 // write the explicit clobber",
            #[cfg_attr(all(), cfg(any()))]
            "ud2",
            "add {code}, /* increment */ 1",
            #[cfg(not(any()))]
            code = inout(reg) code,
            out("rax") _,
            options(nomem, nostack),
        );
        asm!("nop # {raw}", options(raw, nostack, preserves_flags));
        asm!("syscall", in("rax") 60_u64, in("rdi") code, options(noreturn, nostack));
    }
}

fn main() {
    rg_assembly_control();
}
