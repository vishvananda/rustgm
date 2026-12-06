impl Clone for u32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u32 {}

pub unsafe fn write_one<T>(destination: *mut f64) {
    unsafe {
        crate::arch::asm!(
            "fld1",
            "fstp qword ptr [{destination}]",
            destination = in(reg) destination,
            out("st(0)") _,
            lateout("mm7") _,
            out("tmm7") _,
            options(nostack),
        );
    }
}
