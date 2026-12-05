pub fn templated_label<T>() {
    unsafe {
        asm!("jmp {exit}", exit = label {});
    }
}
