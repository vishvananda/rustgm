#![feature(auto_traits, const_trait_impl, const_destruct, intrinsics, no_core, lang_items, rustc_attrs, repr_simd, simd_ffi,min_adt_const_params)]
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
struct Words([i32; 4]);

#[lang = "structural_peq"]
pub trait Structural {}
#[rustc_diagnostic_item = "Eq"]
pub trait Equal {}
#[lang = "const_param_ty"]
pub trait ConstParameter: Structural + Equal {}

pub enum SimdAlign {
    Unaligned,
    Element,
    Vector,
}

impl Structural for SimdAlign {}
impl Equal for SimdAlign {}
impl ConstParameter for SimdAlign {}
impl Structural for usize {}
impl Equal for usize {}
impl ConstParameter for usize {}

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_masked_load<V, U, T, const ALIGN: SimdAlign>(mask: V, ptr: U, val: T) -> T;

#[repr(C, packed)]
struct PackedWords(u8, [i32; 4]);

const BAD: Words = unsafe {
    let data = PackedWords(0, [11, 13, 19, 23]);
    simd_masked_load::<Words, *const i32, Words, {SimdAlign::Vector}>(
        Words([0, 0, 0, 0]),
        (&raw const data.1) as *const i32,
        Words([2, 3, 5, 7]),
    )
};

fn main() { let _ = BAD; }
