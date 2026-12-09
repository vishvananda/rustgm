#[repr(C)]
pub struct Pair {
    pub real: f64,
    pub code: u64,
}

unsafe extern "sysv64-unwind" {
    fn cpp_probe(code: i32) -> i32;
}

#[unsafe(no_mangle)]
pub extern "sysv64" fn echo_pair(value: Pair) -> Pair {
    Pair {
        real: value.real,
        code: value.code,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "sysv64-unwind" fn relay_unwind(code: i32) -> i32 {
    unsafe { cpp_probe(code) }
}
