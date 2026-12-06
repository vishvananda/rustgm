pub fn templated_unwind<T>() {
    unsafe {
        asm!("nop", options(may_unwind));
    }
}
