pub fn templated_vector_output<T>() {
    unsafe {
        asm!("pxor xmm0, xmm0", out("xmm0") _, options(nostack));
    }
}
