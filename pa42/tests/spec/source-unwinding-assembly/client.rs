#![feature(no_core, asm_native_fixture)]
#![no_core]
extern crate base;

#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn observe_assembly(which: i32, output: *mut i32, effect: *mut i32) {
    unsafe { base::templated_unwind::<i32>(which, output, effect) }
}
