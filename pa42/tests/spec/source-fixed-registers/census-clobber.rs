pub fn templated_clobber<T>() {
    unsafe {
        asm!("nop", clobber_abi("C"), options(nostack));
    }
}
