fn symbol_target() {}

pub fn templated_symbol<T>() -> u64 {
    let address: u64;
    unsafe {
        asm!(
            "lea {0}, [rip + {target}]",
            out(reg) address,
            target = sym symbol_target,
            options(nomem, nostack),
        );
    }
    address
}
