pub fn high_byte<T>(mut value: u64) -> u64 {
    unsafe {
        asm!("add {value:h}, 3", value = inout(reg_abcd) value, options(nomem, nostack));
    }
    value
}

pub fn word_view<T>(mut value: u16) -> u16 {
    unsafe {
        asm!(
            "add {value:x}, 5",
            "add {value:l}, 3",
            value = inout(reg) value,
            options(nomem, nostack),
        );
    }
    value
}
