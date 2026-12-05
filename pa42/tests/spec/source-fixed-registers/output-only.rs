pub fn output_only<T>(value: u32) -> u32 {
    unsafe {
        asm!(
            "xor eax, eax",
            "mov {temporary:e}, 0x31415926",
            temporary = out(reg) _,
            out("eax") _,
            options(nomem, nostack),
        );
        asm!(
            "rol eax, 9",
            in("eax") value,
            lateout("eax") _,
            options(nomem, nostack),
        );
    }
    value
}
