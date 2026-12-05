pub fn templated_comment<T>() {
    unsafe {
        asm!("nop /* assembly comment */", options(nostack));
    }
}
