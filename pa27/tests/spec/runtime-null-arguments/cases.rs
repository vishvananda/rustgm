#![cfg_attr(not(rustc_oracle), feature(no_core, lang_items, rustc_attrs))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![allow(dead_code, internal_features, unused_mut)]
#![cfg_attr(case_allow, allow(invalid_null_arguments))]
#![cfg_attr(case_warn, warn(invalid_null_arguments))]
#![cfg_attr(case_expect, expect(invalid_null_arguments))]
#![cfg_attr(case_forbid, forbid(invalid_null_arguments))]

#[cfg(rustc_oracle)]
use std::{ptr, slice};

#[cfg(not(rustc_oracle))]
mod provider {
    #[lang = "pointee_sized"]
    pub trait PointeeSized {}
    #[lang = "meta_sized"]
    pub trait MetaSized: PointeeSized {}
    #[lang = "sized"]
    pub trait Sized: MetaSized {}
}

#[cfg(not(rustc_oracle))]
mod ptr {
    // Source-identity reductions. These are never executed.
    #[rustc_diagnostic_item = "ptr_null"]
    pub fn null<T>() -> *const T {
        0usize as *const T
    }
    #[rustc_diagnostic_item = "ptr_null_mut"]
    pub fn null_mut<T>() -> *mut T {
        0usize as *mut T
    }
    #[rustc_diagnostic_item = "ptr_read"]
    pub unsafe fn read<T>(_: *const T) -> T {
        loop {}
    }
    #[rustc_diagnostic_item = "ptr_read_unaligned"]
    pub unsafe fn read_unaligned<T>(_: *const T) -> T {
        loop {}
    }
    #[rustc_diagnostic_item = "ptr_replace"]
    pub unsafe fn replace<T>(_: *mut T, _: T) -> T {
        loop {}
    }
    #[rustc_diagnostic_item = "ptr_write"]
    pub unsafe fn write<T>(_: *mut T, _: T) {}
    #[rustc_diagnostic_item = "ptr_write_bytes"]
    pub unsafe fn write_bytes<T>(_: *mut T, _: u8, _: usize) {}
    #[rustc_diagnostic_item = "ptr_write_unaligned"]
    pub unsafe fn write_unaligned<T>(_: *mut T, _: T) {}
    #[rustc_diagnostic_item = "ptr_copy"]
    pub unsafe fn copy<T>(_: *const T, _: *mut T, _: usize) {}
    #[rustc_diagnostic_item = "ptr_copy_nonoverlapping"]
    pub unsafe fn copy_nonoverlapping<T>(_: *const T, _: *mut T, _: usize) {}
    #[rustc_diagnostic_item = "ptr_swap"]
    pub unsafe fn swap<T>(_: *mut T, _: *mut T) {}
    #[rustc_diagnostic_item = "ptr_swap_nonoverlapping"]
    pub unsafe fn swap_nonoverlapping<T>(_: *mut T, _: *mut T, _: usize) {}
}

#[cfg(not(rustc_oracle))]
mod slice {
    #[rustc_diagnostic_item = "slice_from_raw_parts"]
    pub unsafe fn from_raw_parts<'a, T>(_: *const T, _: usize) -> &'a [T] {
        loop {}
    }
    #[rustc_diagnostic_item = "slice_from_raw_parts_mut"]
    pub unsafe fn from_raw_parts_mut<'a, T>(_: *mut T, _: usize) -> &'a mut [T] {
        loop {}
    }
}

#[cfg(case_read)]
pub unsafe fn check() {
    let _ = unsafe { ptr::read(ptr::null::<u8>()) };
}
#[cfg(case_read_unaligned)]
pub unsafe fn check() {
    let _ = unsafe { ptr::read_unaligned(0usize as *const u32) };
}
#[cfg(case_replace)]
pub unsafe fn check() {
    let _ = unsafe { ptr::replace(ptr::null_mut::<u8>(), 7) };
}
#[cfg(any(case_write, case_allow, case_warn, case_expect, case_cap))]
pub unsafe fn check() {
    unsafe { ptr::write(ptr::null_mut::<u8>(), 7) };
}
#[cfg(case_write_unaligned)]
pub unsafe fn check() {
    unsafe { ptr::write_unaligned(0usize as *mut u32, 7) };
}
#[cfg(case_fill)]
pub unsafe fn check() {
    unsafe { ptr::write_bytes(ptr::null_mut::<u8>(), 7, 0) };
}
#[cfg(case_copy_source)]
pub unsafe fn check(other: *mut u8) {
    unsafe { ptr::copy(ptr::null(), other, 0) };
}
#[cfg(case_copy_destination)]
pub unsafe fn check(other: *const u8) {
    unsafe { ptr::copy(other, ptr::null_mut(), 0) };
}
#[cfg(case_disjoint_copy)]
pub unsafe fn check(other: *const u8) {
    unsafe { ptr::copy_nonoverlapping(other, 0usize as *mut u8, 0) };
}
#[cfg(case_swap)]
pub unsafe fn check(other: *mut u8) {
    unsafe { ptr::swap(ptr::null_mut(), other) };
}
#[cfg(case_disjoint_swap)]
pub unsafe fn check(other: *mut u8) {
    unsafe { ptr::swap_nonoverlapping(other, ptr::null_mut(), 0) };
}
#[cfg(case_slice)]
pub unsafe fn check() {
    let _ = unsafe { slice::from_raw_parts(ptr::null::<()>(), 0) };
}
#[cfg(case_slice_mut)]
pub unsafe fn check() {
    let _ = unsafe { slice::from_raw_parts_mut(ptr::null_mut::<()>(), 0) };
}
#[cfg(case_alias)]
pub unsafe fn check() {
    let zero = 0usize;
    let pointer = zero as *const u8;
    let alias = pointer;
    let _ = unsafe { ptr::read(alias) };
}
#[cfg(case_mutable_binding)]
pub unsafe fn check() {
    let mut pointer = ptr::null::<u8>();
    let _ = unsafe { ptr::read(pointer) };
}
#[cfg(case_zst)]
pub unsafe fn check() {
    let _ = unsafe { ptr::read(ptr::null::<()>()) };
}
#[cfg(case_aligned_zst)]
#[repr(align(16))]
pub struct AlignedZst;
#[cfg(case_aligned_zst)]
pub unsafe fn check() {
    let _ = unsafe { ptr::read(ptr::null::<AlignedZst>()) };
}
#[cfg(case_same_name)]
mod ordinary {
    pub unsafe fn read(_: *const u8) {}
    pub fn null() -> *const u8 {
        0usize as *const u8
    }
    pub unsafe fn check() {
        unsafe {
            read(super::ptr::null());
            super::ptr::read(null());
        }
    }
}
#[cfg(case_forbid)]
#[allow(invalid_null_arguments)]
pub unsafe fn check() {
    unsafe { ptr::write(ptr::null_mut::<u8>(), 7) };
}
