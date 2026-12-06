#![feature(no_core, asm_native_fixture)]
#![no_core]
extern crate base;

fn reject() {
    let _: unsafe extern "C" fn(i32) -> i32 = base::throwing_pointer::<i32>();
}
