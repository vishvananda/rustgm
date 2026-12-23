unsafe extern "C" {
    fn shim_triple(value: i32) -> i32;
}

pub fn triple(value: i32) -> i32 {
    unsafe { shim_triple(value) }
}
