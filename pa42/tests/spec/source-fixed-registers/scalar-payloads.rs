pub fn gpr_float<T>(mut value: f32) -> f32 {
    unsafe {
        asm!("not {value:e}", value = inout(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}

pub fn abcd_float<T>(mut value: f64) -> f64 {
    unsafe {
        asm!("not {value:r}", value = inout(reg_abcd) value, options(nomem, nostack, preserves_flags));
    }
    value
}

pub fn fixed_float<T>(mut value: f32) -> f32 {
    unsafe {
        asm!("xor eax, 1", inout("eax") value, options(nomem, nostack));
    }
    value
}

pub fn abcd_pointer<T>(pointer: *mut u32) -> *mut u32 {
    let output: *mut u32;
    unsafe {
        asm!("mov {output:r}, {pointer:r}", output = out(reg_abcd) output,
             pointer = in(reg) pointer, options(nomem, nostack, preserves_flags));
    }
    output
}

pub fn fixed_pointer<T>(pointer: *mut u32) -> *mut u32 {
    let output: *mut u32;
    unsafe {
        asm!("mov rax, rdi", out("rax") output, in("rdi") pointer,
             options(nomem, nostack, preserves_flags));
    }
    output
}

pub fn word_pointer<T>(word: u64) -> *mut u32 {
    let pointer: *mut u32;
    unsafe {
        asm!("mov {value:r}, {value:r}", value = inlateout(reg) word => pointer,
             options(nomem, nostack, preserves_flags));
    }
    pointer
}

pub fn xmm_pointer_word<T>(pointer: *mut u32) -> u64 {
    let word: u64;
    unsafe {
        asm!("movq {value:x}, {value:x}", value = inout(xmm_reg) pointer => word,
             options(nomem, nostack, preserves_flags));
    }
    word
}

pub fn signed_word<T>(word: u32) -> i32 {
    let signed: i32;
    unsafe {
        asm!("mov {value:e}, {value:e}", value = inout(reg) word => signed,
             options(nomem, nostack, preserves_flags));
    }
    signed
}
