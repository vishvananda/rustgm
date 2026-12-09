#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
extern "C-unwind" fn pair_direct(value: base::Pair) -> base::Pair {
    base::direct::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C-unwind" fn pair_pointer(value: base::Pair) -> base::Pair {
    let selected: unsafe extern "sysv64" fn(base::Pair) -> base::Pair = base::pointer::<u8>();
    unsafe { selected(value) }
}

#[unsafe(no_mangle)]
extern "C-unwind" fn var_direct(tag: i32) -> i32 {
    base::var_direct::<u8>(tag)
}

#[unsafe(no_mangle)]
extern "C-unwind" fn var_pointer(tag: i32) -> i32 {
    let selected: unsafe extern "sysv64" fn(i32, ...) -> i32 = base::var_pointer::<u8>();
    unsafe { selected(tag, 11i32, 3.25f64) }
}

#[unsafe(no_mangle)]
extern "C-unwind" fn through_unwind(tag: i32) -> i32 {
    let selected: unsafe extern "sysv64-unwind" fn(i32) -> i32 = base::unwind_pointer::<u8>();
    unsafe { selected(tag) }
}
