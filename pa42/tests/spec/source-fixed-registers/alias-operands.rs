impl Clone for u8 {
    fn clone(&self) -> Self { *self }
}
impl Copy for u8 {}
impl Clone for u16 {
    fn clone(&self) -> Self { *self }
}
impl Copy for u16 {}
impl Clone for f64 {
    fn clone(&self) -> Self { *self }
}
impl Copy for f64 {}

pub unsafe fn narrow_fixed<T>(mut lo: u8, mut hi: u16, result: *mut u16) -> u8 {
    unsafe {
        asm!(
            "add al, 2",
            "add r8w, 5",
            inout("al") lo,
            inout("r8w") hi,
            options(nomem, nostack),
        );
        *result = hi;
    }
    lo
}

pub fn fixed_vector<T>(mut value: f32) -> f32 {
    unsafe {
        asm!(
            "test eax, eax",
            "addss xmm0, xmm0",
            in("eax") 17_u32,
            inout("xmm0") value,
            options(nomem, nostack),
        );
    }
    value
}

pub fn discard_vector<T>(value: f32) -> f32 {
    unsafe {
        asm!("pxor xmm0, xmm0", out("xmm0") _, options(nomem, nostack));
    }
    value
}

pub fn scalar_vector<T>(mut value: f64) -> f64 {
    unsafe {
        asm!("addsd {v:x}, {v:x}", v = inout(xmm_reg) value, options(nomem, nostack));
    }
    value
}
