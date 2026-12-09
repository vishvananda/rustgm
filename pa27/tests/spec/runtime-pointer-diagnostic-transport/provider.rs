#![feature(no_core, lang_items, rustc_attrs, auto_traits)]
#![no_core]
#![allow(internal_features)]

#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}
#[lang = "freeze"]
pub unsafe auto trait Freeze {}

#[lang = "legacy_receiver"]
pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
impl<T: PointeeSized> LegacyReceiver for &mut T {}

#[lang = "clone"]
pub trait Clone: Sized {
    #[lang = "clone_fn"]
    fn clone(&self) -> Self;
}
#[lang = "copy"]
pub trait Copy: Clone {}

impl<T: PointeeSized> Clone for &T {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: PointeeSized> Copy for &T {}

impl Clone for u32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u32 {}

#[rustc_diagnostic_item = "ptr_null_mut"]
pub const fn null_mut<T>() -> *mut T {
    0usize as *mut T
}

#[rustc_diagnostic_item = "ptr_from_ref"]
pub const fn from_ref<T>(value: &T) -> *const T {
    value as *const T
}

// This reduction tests declaration identity, not an implementation of core::ptr.
#[cfg(not(wrong_shape))]
#[rustc_diagnostic_item = "ptr_write"]
pub unsafe fn write<T>(_: *mut T, _: T) {}

pub unsafe fn lookalike_write<T>(_: *mut T, _: T) {}

#[cfg(wrong_shape)]
#[rustc_diagnostic_item = "ptr_write"]
pub unsafe fn write<T>(_: u32, _: T) {}
