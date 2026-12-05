#![deny(ffi_unwind_calls)]

unsafe extern "C-unwind" {
    fn foreign();
}

pub extern "C-unwind" fn propagates() {
    unsafe { foreign() }
}
