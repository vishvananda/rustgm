#![feature(auto_traits, const_trait_impl, const_destruct, intrinsics, no_core, lang_items, rustc_attrs, repr_simd, simd_ffi)]
#![no_core]
#![allow(internal_features)]

#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}

#[lang = "legacy_receiver"]
pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
#[lang = "freeze"]
pub unsafe auto trait Freeze {}

#[lang = "clone"]
pub trait Clone: Sized {
    #[lang = "clone_fn"]
    fn clone(&self) -> Self;
}
#[lang = "copy"]
pub trait Copy: Clone {}

#[lang = "destruct"]
#[rustc_deny_explicit_impl]
#[rustc_dyn_incompatible_trait]
pub const trait Destruct: PointeeSized {}

#[repr(simd)]
struct Floats([f32; 4]);

#[repr(simd)]
struct Words([i32; 4]);

#[rustc_intrinsic]
#[rustc_nounwind]
const unsafe fn simd_cast<T, U>(x: T) -> U;

const OUTSIDE_RANGE: Words = unsafe { simd_cast(Floats([1.0e30, 0.0, 0.0, 0.0])) };

fn main() {
    let _ = OUTSIDE_RANGE;
}
