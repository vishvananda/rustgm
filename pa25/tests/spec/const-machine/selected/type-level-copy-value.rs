#![feature(no_core,lang_items,auto_traits)]
#![no_core]
#![allow(internal_features,dead_code)]
#[lang="pointee_sized"] pub trait PointeeSized {}
#[lang="meta_sized"] pub trait MetaSized:PointeeSized {}
#[lang="sized"] pub trait Sized:MetaSized {}
#[lang="legacy_receiver"] pub trait LegacyReceiver:PointeeSized {}
impl<T:PointeeSized> LegacyReceiver for &T {}
impl<T:PointeeSized> LegacyReceiver for &mut T {}
#[lang="freeze"] pub unsafe auto trait Freeze {}
#[lang="clone"] pub trait Clone:Sized { #[lang="clone_fn"] fn clone(&self)->Self; }
#[lang="copy"] pub trait Copy:Clone {}
impl Clone for i32 { fn clone(&self)->Self {*self} }
impl Copy for i32 {}
pub struct Range<const N: i32>;
pub struct Date { value: i32 }
impl Clone for Date { fn clone(&self) -> Self { *self } }
impl Copy for Date {}
impl Date {
    pub const MIN: Self = Self { value: 3 };
    pub const fn day(self) -> i32 { self.value }
    // The type-level constant reads `self` twice, which copies a Copy date.
    pub const fn pair(self) -> (i32, i32) { (self.day(), self.day()) }
}
pub type Days = Range<{ Date::MIN.pair().1 }>;
pub const DAYS: Days = Range::<4>;
