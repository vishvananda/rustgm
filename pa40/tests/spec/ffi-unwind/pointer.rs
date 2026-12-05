#![deny(ffi_unwind_calls)]

pub fn propagates(callback: &extern "C-unwind" fn()) {
    callback();
}
