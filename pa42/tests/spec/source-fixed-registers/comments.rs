pub fn assembler_comments<T>(mut value: u32) -> u32 {
    unsafe {
        asm!(
            "add {value:e}, 7 /* comment between instructions */",
            "add {value:e}, 3 // comment to the end of the line",
            value = inout(reg) value,
            options(nomem, nostack),
        );
    }
    value
}
