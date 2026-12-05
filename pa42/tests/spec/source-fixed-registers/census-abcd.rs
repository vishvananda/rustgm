pub fn templated_abcd<T>(value: u32) {
    unsafe {
        asm!("test {value:e}, {value:e}", value = in(reg_abcd) value, options(nomem, nostack));
    }
}
