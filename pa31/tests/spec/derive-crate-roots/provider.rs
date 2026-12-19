#![feature(no_core, lang_items, rustc_attrs, decl_macro, allow_internal_unstable, coverage_attribute, structural_match)]
#![no_core]
#![allow(internal_features, dead_code)]
extern crate self as core;
#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}
#[lang = "legacy_receiver"]
pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
#[lang = "copy"]
pub trait Copy {}
impl Copy for u8 {}
#[lang = "eq"]
pub trait PartialEq<Rhs: PointeeSized = Self>: PointeeSized {
    fn eq(&self, other: &Rhs) -> bool;
}
impl PartialEq for u8 {
    fn eq(&self, other: &u8) -> bool { *self == *other }
}
#[rustc_builtin_macro]
pub macro derive($item:item) {}
#[rustc_builtin_macro]
#[allow_internal_unstable(core_intrinsics, structural_match)]
pub macro PartialEq($item:item) {}
#[rustc_builtin_macro]
#[allow_internal_unstable(core_intrinsics, derive_eq_internals, structural_match)]
#[allow_internal_unstable(coverage_attribute)]
pub macro Eq($item:item) {}
pub mod marker {
    #[lang = "structural_peq"]
    pub trait StructuralPartialEq {}
    #[lang = "phantom_data"]
    pub struct PhantomData<T: crate::PointeeSized>;
}
pub mod cmp {
    pub use crate::PartialEq;
    pub trait Eq: PartialEq<Self> + crate::PointeeSized {
        #[coverage(off)]
        fn assert_fields_are_eq(&self) {}
    }
    impl Eq for u8 {}
    pub struct AssertParamIsEq<T: Eq + crate::PointeeSized> {
        _field: crate::marker::PhantomData<T>,
    }
}
// A bitflags-style macro: the struct it writes names this crate's types
// through `$crate`, and the caller's derives copy those field types.
#[macro_export]
macro_rules! declare {
    ($(#[$outer:meta])* $vis:vis struct $name:ident($inner:ty)) => {
        $(#[$outer])* $vis struct $name($crate::Holder<$inner>);
    };
    ($(#[$outer:meta])* $vis:vis struct $name:ident) => {
        $(#[$outer])* $vis struct $name($crate::Holder<$crate::Inner>);
    };
}
#[derive(PartialEq, Eq)]
pub struct Holder<T>(pub T);
// Unlike the clients' `Inner`, this one has no `Eq`.
#[derive(PartialEq)]
pub struct Inner(pub u8);
