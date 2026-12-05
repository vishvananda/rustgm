#![deny(ffi_unwind_calls, unfulfilled_lint_expectations)]

unsafe extern "C-unwind" {
    fn foreign();
}

pub extern "C" fn stops_unwind(callback: extern "C-unwind" fn()) {
    unsafe { foreign() }
    callback();
}

pub extern "C-unwind" fn defined_here() {}

pub fn known_target() {
    defined_here();
}

#[expect(ffi_unwind_calls)]
pub extern "C" fn closure_has_its_own_abi() {
    let run = || unsafe { foreign() };
    run();
}
