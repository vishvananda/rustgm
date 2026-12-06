#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn observe_varargs(value: i32) -> i32 {
    unsafe { base::templated_varargs::<i32>(value) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn observe_pointer(value: i32) -> i32 {
    unsafe { base::templated_pointer::<i32>(value) }
}
