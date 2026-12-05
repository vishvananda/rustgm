pub fn sysv_clobber<T>(value: u64) -> u64 {
    let answer: u32;
    unsafe {
        asm!(
            "xor edi, edi",
            "mov eax, 42",
            in("rdi") value,
            lateout("eax") answer,
            clobber_abi("C"),
            options(nostack),
        );
    }
    match answer {
        42 => value,
        _ => 0,
    }
}

pub fn win64_clobber<T>(value: u64) -> u64 {
    let answer: u32;
    unsafe {
        asm!(
            "xor ecx, ecx",
            "mov eax, 43",
            in("rcx") value,
            lateout("eax") answer,
            clobber_abi("win64"),
            options(nostack),
        );
    }
    match answer {
        43 => value,
        _ => 0,
    }
}
