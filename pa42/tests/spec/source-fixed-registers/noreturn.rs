pub fn stop<T>() -> ! {
    unsafe {
        asm!("syscall", in("rax") 60_u64, in("rdi") 0_u64, options(noreturn, nostack));
    }
}
