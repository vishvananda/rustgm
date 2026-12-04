#![feature(intrinsics,rustc_attrs)]
#![feature(no_core, lang_items)]
#![no_core]
#![allow(internal_features, dead_code)]
#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}
#[lang = "legacy_receiver"] pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
impl<T: PointeeSized> LegacyReceiver for &mut T {}
#[lang = "clone"] pub trait Clone: Sized { #[lang = "clone_fn"] fn clone(&self) -> Self; }
#[lang = "copy"] pub trait Copy: Clone {}
impl Clone for u8 { fn clone(&self) -> Self { *self } }
impl Copy for u8 {}
pub mod intrinsics {
    #[rustc_intrinsic] pub const fn size_of<T>() -> usize;
}
pub trait SizedTypeProperties: Sized {
    #[lang = "mem_size_const"] const SIZE: usize = intrinsics::size_of::<Self>();
}
impl<T> SizedTypeProperties for T {}
pub trait Storage { type Out; }
pub struct Borrowed<'a>(&'a u8);
impl<'a> Storage for Borrowed<'a> { type Out = &'a u8; }
pub struct Held<T: Storage> { value: T::Out, source: T }
pub fn size_of_value<T>(_: &T) -> usize { <T as SizedTypeProperties>::SIZE }
pub fn observed_size() -> usize {
    let byte = 3u8;
    let held = Held { value: &byte, source: Borrowed(&byte) };
    size_of_value(&held)
}
