pub fn templated_constant<const VALUE: u32>() -> u32 {
    let value: u32;
    unsafe {
        asm!(
            "mov {0:e}, {n}",
            "add {0:e}, 1",
            out(reg) value,
            n = const VALUE,
            options(nomem, nostack),
        );
    }
    value
}
