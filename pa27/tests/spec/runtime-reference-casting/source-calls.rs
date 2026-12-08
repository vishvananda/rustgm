#![cfg_attr(not(rustc_oracle), feature(no_core, lang_items, rustc_attrs, auto_traits, negative_impls, freeze_impls))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![allow(dead_code, internal_features)]

#[cfg(rustc_oracle)]
use std::{cell::UnsafeCell, ptr};

#[cfg(not(rustc_oracle))]
mod provider {
    #[lang = "pointee_sized"]
    pub trait PointeeSized {}
    #[lang = "meta_sized"]
    pub trait MetaSized: PointeeSized {}
    #[lang = "sized"]
    pub trait Sized: MetaSized {}
    #[lang = "freeze"]
    pub unsafe auto trait Freeze {}

    #[lang = "unsafe_cell"]
    #[repr(transparent)]
    pub struct UnsafeCell<T> {
        value: T,
    }
    impl<T> !Freeze for UnsafeCell<T> {}
    impl<T> UnsafeCell<T> {
        #[rustc_diagnostic_item = "unsafe_cell_raw_get"]
        pub const fn raw_get(this: *const Self) -> *mut T {
            this as *mut T
        }
    }
}

#[cfg(not(rustc_oracle))]
use provider::UnsafeCell;

#[cfg(not(rustc_oracle))]
mod ptr {
    // These source-identity reductions are never executed.
    #[rustc_diagnostic_item = "ptr_from_ref"]
    pub fn from_ref<T>(value: &T) -> *const T {
        value as *const T
    }
    #[rustc_diagnostic_item = "ptr_write"]
    pub unsafe fn write<T>(_: *mut T, _: T) {}
    #[rustc_diagnostic_item = "ptr_write_volatile"]
    pub unsafe fn write_volatile<T>(_: *mut T, _: T) {}
    #[rustc_diagnostic_item = "ptr_write_unaligned"]
    pub unsafe fn write_unaligned<T>(_: *mut T, _: T) {}
}

#[cfg(case_write)]
pub fn check(x: &u32) {
    unsafe { ptr::write(ptr::from_ref(x) as *mut u32, 9); };
}

#[cfg(case_write_volatile)]
pub fn check(x: &u32) {
    unsafe { ptr::write_volatile(x as *const u32 as *mut u32, 9); };
}

#[cfg(case_write_unaligned)]
pub fn check(x: &u32) {
    unsafe { ptr::write_unaligned(x as *const u32 as *mut u32, 9); };
}

#[cfg(case_cell)]
pub fn check(x: &UnsafeCell<u32>) {
    let p = UnsafeCell::raw_get(x as *const UnsafeCell<u32>);
    unsafe { *p = 9; };
}

#[cfg(case_frozen_cell_cast)]
pub fn check(x: &u32) {
    let p = UnsafeCell::raw_get(x as *const u32 as *const UnsafeCell<u32>);
    unsafe { *p = 9; };
}

#[cfg(case_generic_cell_cast)]
pub fn check<T>(x: &T, replacement: T) {
    let p = UnsafeCell::raw_get(x as *const T as *const UnsafeCell<T>);
    unsafe { *p = replacement; };
}

#[cfg(case_cell_without_get)]
pub fn check(x: &UnsafeCell<u32>) {
    let p = x as *const UnsafeCell<u32> as *mut u32;
    unsafe { *p = 9; };
}

#[cfg(case_lookalike)]
pub fn check(x: &u32) {
    mod unrelated {
        pub unsafe fn write<T>(_: *mut T, _: T) {}
    }
    unsafe { unrelated::write(x as *const u32 as *mut u32, 9); };
}
