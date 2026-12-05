#![deny(ffi_unwind_calls, unfulfilled_lint_expectations)]

unsafe extern "C-unwind" {
    fn foreign();
}

#[cfg(panic = "abort")]
pub fn inactive(_: MissingType) {}

#[cfg(panic = "unwind")]
#[expect(ffi_unwind_calls)]
pub fn expected_foreign_call() {
    unsafe { foreign() }
}

#[expect(ffi_unwind_calls)]
pub fn expected_pointer_call(callback: extern "C-unwind" fn()) {
    callback();
}
