#![deny(ffi_unwind_calls)]

unsafe extern "C-unwind" {
    fn foreign();
}

#[cfg(panic = "unwind")]
pub fn inactive(_: MissingType) {}

#[cfg(panic = "abort")]
pub extern "C-unwind" fn abort_strategy(callback: extern "C-unwind" fn()) {
    unsafe { foreign() }
    callback();
}
