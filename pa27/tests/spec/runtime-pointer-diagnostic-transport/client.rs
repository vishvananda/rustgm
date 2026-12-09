#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![cfg_attr(warning_case, warn(invalid_null_arguments))]

#[cfg(rustc_oracle)]
use std::ptr as base;

#[cfg(null_case)]
pub fn null() {
    use base::write as store;
    unsafe {
        store(base::null_mut::<u32>(), 9);
    }
}

#[cfg(cast_case)]
pub fn cast(value: &u32) {
    unsafe {
        base::write(base::from_ref(value) as *mut u32, 9);
    }
}

#[cfg(lookalike_case)]
pub fn lookalike() {
    #[cfg(rustc_oracle)]
    unsafe fn lookalike_write<T>(_: *mut T, _: T) {}
    #[cfg(not(rustc_oracle))]
    use base::lookalike_write;
    unsafe {
        lookalike_write(base::null_mut::<u32>(), 9);
    }
}

#[cfg(valid_case)]
pub fn valid() -> u32 {
    let mut value = 5;
    unsafe {
        base::write(&raw mut value, 9);
    }
    value
}
