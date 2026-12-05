pub fn templated_output<T>() {
    unsafe {
        asm!("xor eax, eax", out("eax") _, options(nostack));
    }
}
