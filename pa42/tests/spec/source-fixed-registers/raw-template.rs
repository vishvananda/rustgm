pub fn raw_template<T>(mut value: u32) -> u32 {
    unsafe {
        asm!("add eax, 1 # {literal}", inlateout("eax") value, options(raw, nomem, nostack));
    }
    value
}
