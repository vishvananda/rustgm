use crate::arch::asm;

impl Clone for u32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u32 {}

unsafe extern "C" {
    fn rg_observe_clobbers();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_special_clobbers(destination: *mut f64, value: u32) -> u32 {
    unsafe {
        asm!(
            "fld1",
            "fstp qword ptr [{destination}]",
            destination = in(reg) destination,
            out("st(0)") _,
            options(nostack),
        );
        asm!("emms", lateout("mm7") _, options(nostack));
        asm!("nop", out("tmm7") _, options(nostack, nomem, preserves_flags));
        asm!(
            "nop",
            out("st(0)") _,
            lateout("mm7") _,
            out("tmm7") _,
            clobber_abi("sysv64"),
            options(nostack, nomem, preserves_flags),
        );
    }
    value
}

fn main() {
    unsafe { rg_observe_clobbers() }
}
