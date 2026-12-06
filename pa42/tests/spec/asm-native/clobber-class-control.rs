use crate::arch::asm;

#[cfg(mixed_clobber)]
impl Clone for u32 {
    fn clone(&self) -> Self { *self }
}
#[cfg(mixed_clobber)]
impl Copy for u32 {}

#[cfg(x87_clobber)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clobber_x87() {
    unsafe { asm!("", out("st") _, out("st(7)") _); }
}

#[cfg(mmx_clobber)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clobber_mmx() {
    unsafe { asm!("", lateout("mm7") _); }
}

#[cfg(tile_clobber)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clobber_tile() {
    unsafe { asm!("", out("tmm7") _); }
}

#[cfg(generic_clobber)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn generic_clobber() {
    unsafe { asm!("# {register}", register = out(x87_reg) _); }
}

#[cfg(mixed_clobber)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mixed_clobber() -> u32 {
    let value: u32;
    unsafe {
        asm!("mov {result:e}, 7", out("st") _, out("mm0") _, out("tmm7") _,
            result = lateout(reg) value);
    }
    value
}

#[cfg(overlap)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn overlapping_clobber() {
    unsafe { asm!("", out("st") _, lateout("st(0)") _); }
}

fn main() {}
