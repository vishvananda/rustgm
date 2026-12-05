pub unsafe fn call_pointer(pointer: unsafe extern "custom" fn()) {
    unsafe { pointer() }
}
