pub fn templated_constant<T>() -> u32 {
    let value: u32;
    unsafe {
        asm!("mov {0:e}, {n}", out(reg) value, n = const 41, options(nomem, nostack));
    }
    value
}
