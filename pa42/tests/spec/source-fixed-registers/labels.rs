pub fn labelled_paths<T>(value: u32) -> u32 {
    let mut result = 11;
    unsafe {
        crate::arch::asm!(
            "cmp {value:e}, 23",
            "je {first}",
            "cmp {value:e}, 29",
            "je {second}",
            value = in(reg) value,
            first = label { result = 71; },
            second = label { result = 91; },
            options(nomem, nostack),
        );
    }
    result
}

pub fn labelled_jump<T>(value: u32) -> u32 {
    let result;
    unsafe {
        crate::arch::asm!(
            "test {value:e}, {value:e}",
            "jz {zero}",
            "jmp {nonzero}",
            value = in(reg) value,
            zero = label { result = 17; },
            nonzero = label { result = 19; },
            options(nomem, nostack, noreturn),
        );
    }
    result
}

pub fn labelled_output<T>(value: u32) -> u32 {
    let result: u32;
    unsafe {
        crate::arch::asm!(
            "test {value:e}, {value:e}",
            "mov {result:e}, 31",
            "jne {done}",
            "mov {result:e}, 29",
            value = in(reg) value,
            result = lateout(reg) result,
            done = label { return result; },
            options(nomem, nostack),
        );
    }
    result
}
