#![feature(intrinsics,auto_traits,asm_native_fixture)]
#![cfg_attr(rustc_oracle, no_main)]
#![feature(repr_simd,simd_ffi,min_adt_const_params)]
#![feature(no_core,lang_items,rustc_attrs,fundamental,staged_api,const_trait_impl,const_destruct,decl_macro)]
#![unstable(feature="asm_native_fixture",issue="none")]
#![no_core]
#![allow(internal_features,dead_code,unused_variables)]
#[lang = "pointee_sized"]
#[diagnostic::on_unimplemented(
    message = "values of type `{Self}` may or may not have a size",
    label = "may or may not have a known size"
)]
#[fundamental]
#[rustc_specialization_trait]
#[rustc_deny_explicit_impl]
#[rustc_coinductive]
pub trait PointeeSized {
    // Empty
}
#[lang = "meta_sized"]
#[diagnostic::on_unimplemented(
    message = "the size for values of type `{Self}` cannot be known",
    label = "doesn't have a known size"
)]
#[fundamental]
#[rustc_specialization_trait]
#[rustc_deny_explicit_impl]
// `MetaSized` being coinductive, despite having supertraits, is okay for the same reasons as
// `Sized` above.
#[rustc_coinductive]
pub trait MetaSized: PointeeSized {
    // Empty
}
#[lang = "sized"]
#[diagnostic::on_unimplemented(
    message = "the size for values of type `{Self}` cannot be known at compilation time",
    label = "doesn't have a size known at compile-time"
)]
#[fundamental] // for Default, for example, which requires that `[T]: !Default` be evaluatable
#[rustc_specialization_trait]
#[rustc_deny_explicit_impl]
#[rustc_dyn_incompatible_trait]
// `Sized` being coinductive, despite having supertraits, is okay as there are no user-written impls,
// and we know that the supertraits are always implemented if the subtrait is just by looking at
// the builtin impls.
#[rustc_coinductive]
pub trait Sized: MetaSized {
    // Empty.
}
#[lang = "legacy_receiver"]
pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
impl<T: PointeeSized> LegacyReceiver for &mut T {}
#[lang = "clone"]
pub trait Clone: Sized { #[lang = "clone_fn"] fn clone(&self) -> Self; }
#[lang = "copy"]
pub trait Copy: Clone {}
#[unstable(feature="const_destruct",issue="133214")]
#[rustc_const_unstable(feature="const_destruct",issue="133214")]
#[lang="destruct"]#[rustc_deny_explicit_impl]#[rustc_dyn_incompatible_trait]
pub const trait Destruct:PointeeSized{}
impl<T> Clone for *mut T{fn clone(&self)->Self{*self}}impl<T> Copy for *mut T{}
impl<T> Clone for *const T{fn clone(&self)->Self{*self}}impl<T> Copy for *const T{}
impl Clone for f32{fn clone(&self)->Self{*self}}impl Copy for f32{}
// The source-owned `core::arch::asm` declaration and the builtin `concat!`.
pub mod arch {
    #[stable(feature = "asm", since = "1.59.0")]
    #[rustc_builtin_macro]
    pub macro asm("assembly template", $(operands,)* $(options($(option),*))?) {}
}
#[rustc_builtin_macro(concat)]
macro_rules! concat { ($($t:tt)*) => {}; }

#[lang = "freeze"]
pub unsafe auto trait Freeze {}

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

#[repr(simd)]
pub struct __m128([f32; 4]);

#[repr(C)]
pub union VectorUnion {
    vector: __m128,
    integer: u64,
}

#[repr(simd)]
pub struct Words([i32; 4]);

#[allow(non_camel_case_types)]
pub type __m128i = Words;

impl Clone for i32 {
    fn clone(&self) -> Self { *self }
}
impl Copy for i32 {}

#[repr(simd)]
pub struct Wide([u64; 4]);

#[repr(simd)]
pub struct Doubles([f64; 2]);

#[allow(non_camel_case_types)]
pub type __m128d = Doubles;

#[repr(simd)]
pub struct DoubleWords([i64; 2]);

#[repr(simd)]
pub struct ByteMask([u8; 4]);

#[repr(simd)]
pub struct ByteFlags([i8; 16]);

#[repr(simd)]
pub struct TenWords([i32; 10]);

impl Clone for u64 {
    fn clone(&self) -> Self { *self }
}
impl Copy for u64 {}

#[repr(simd)]
struct SmallWords([i16; 4]);

#[repr(simd)]
struct UnsignedWords([u32; 4]);

// Original core::intrinsics::simd declarations.
#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_cast<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_as<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_add<T>(x: T, y: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_sub<T>(lhs: T, rhs: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_mul<T>(x: T, y: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_saturating_add<T>(x: T, y: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_saturating_sub<T>(lhs: T, rhs: T) -> T;

#[rustc_nounwind]
#[rustc_intrinsic]
pub const unsafe fn simd_splat<T, U>(value: U) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_neg<T>(x: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_fabs<T>(x: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_eq<T, U>(x: T, y: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_ne<T, U>(x: T, y: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_lt<T, U>(x: T, y: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_le<T, U>(x: T, y: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_gt<T, U>(x: T, y: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_ge<T, U>(x: T, y: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_select<M, T>(mask: M, if_true: T, if_false: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_select_bitmask<M, T>(m: M, yes: T, no: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_xor<T>(x: T, y: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_bitmask<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_add_ordered<T, U>(x: T, y: U) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_mul_ordered<T, U>(x: T, y: U) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_reduce_add_unordered<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_reduce_mul_unordered<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_min<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_max<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_and<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_or<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_xor<T, U>(x: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_all<T>(x: T) -> bool;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_reduce_any<T>(x: T) -> bool;

#[rustc_nounwind]
#[rustc_intrinsic]
pub const unsafe fn transmute<Src, Dst>(src: Src) -> Dst;

mod mem { pub use crate::transmute; }

// Original stdarch internal helpers.
#[inline(always)]
#[rustc_const_unstable(feature = "stdarch_const_helpers", issue = "none")]
pub(crate) const unsafe fn simd_imax<T: Copy>(a: T, b: T) -> T {
    let mask: T = crate::intrinsics::simd::simd_gt(a, b);
    crate::intrinsics::simd::simd_select(mask, a, b)
}

#[inline(always)]
#[rustc_const_unstable(feature = "stdarch_const_helpers", issue = "none")]
pub(crate) const unsafe fn simd_imin<T: Copy>(a: T, b: T) -> T {
    let mask: T = crate::intrinsics::simd::simd_lt(a, b);
    crate::intrinsics::simd::simd_select(mask, a, b)
}

// Original stdarch SSE arithmetic bodies.
#[inline]
#[target_feature(enable = "sse")]
#[cfg_attr(test, assert_instr(addps))]
#[stable(feature = "simd_x86", since = "1.27.0")]
#[rustc_const_unstable(feature = "stdarch_const_x86", issue = "149298")]
pub const fn _mm_add_ps(a: __m128, b: __m128) -> __m128 {
    unsafe { simd_add(a, b) }
}

#[inline]
#[target_feature(enable = "sse")]
#[cfg_attr(test, assert_instr(subps))]
#[stable(feature = "simd_x86", since = "1.27.0")]
#[rustc_const_unstable(feature = "stdarch_const_x86", issue = "149298")]
pub const fn _mm_sub_ps(a: __m128, b: __m128) -> __m128 {
    unsafe { simd_sub(a, b) }
}

#[inline]
#[target_feature(enable = "sse")]
#[cfg_attr(test, assert_instr(mulps))]
#[stable(feature = "simd_x86", since = "1.27.0")]
#[rustc_const_unstable(feature = "stdarch_const_x86", issue = "149298")]
pub const fn _mm_mul_ps(a: __m128, b: __m128) -> __m128 {
    unsafe { simd_mul(a, b) }
}

#[inline]
#[target_feature(enable = "sse")]
// i586 only seems to generate plain `xor` instructions, so we ignore it.
#[cfg_attr(
    all(test, any(target_arch = "x86_64", target_feature = "sse2")),
    assert_instr(xorps)
)]
#[stable(feature = "simd_x86", since = "1.27.0")]
#[rustc_const_unstable(feature = "stdarch_const_x86", issue = "149298")]
pub const fn _mm_xor_ps(a: __m128, b: __m128) -> __m128 {
    unsafe {
        let a: __m128i = mem::transmute(a);
        let b: __m128i = mem::transmute(b);
        mem::transmute(simd_xor(a, b))
    }
}

// Original shuffle declaration, stdarch macro and SSE function.
#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_shuffle<T, U, V>(x: T, y: T, idx: U) -> V;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_insert<T, U>(x: T, idx: u32, val: U) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_extract<T, U>(x: T, idx: u32) -> U;

#[rustc_nounwind]
#[rustc_intrinsic]
pub const unsafe fn simd_insert_dyn<T, U>(x: T, idx: u32, val: U) -> T;

#[rustc_nounwind]
#[rustc_intrinsic]
pub const unsafe fn simd_extract_dyn<T, U>(x: T, idx: u32) -> U;

pub mod intrinsics {
    pub mod simd {
        pub use crate::{simd_extract, simd_gt, simd_insert, simd_lt, simd_select, simd_shuffle};
    }
}

pub mod core_arch {
    pub mod macros {
#[allow(unused)]
#[repr(simd)]
pub(crate) struct SimdShuffleIdx<const LEN: usize>(pub(crate) [u32; LEN]);
    }
}

#[allow(unused)]
macro_rules! simd_shuffle {
    ($x:expr, $y:expr, $idx:expr $(,)?) => {{
        $crate::intrinsics::simd::simd_shuffle(
            $x,
            $y,
            const { $crate::core_arch::macros::SimdShuffleIdx($idx) },
        )
    }};
}

#[allow(unused)]
macro_rules! simd_insert {
    ($x:expr, $idx:expr, $val:expr $(,)?) => {{ $crate::intrinsics::simd::simd_insert($x, const { $idx }, $val) }};
}

#[allow(unused)]
macro_rules! simd_extract {
    ($x:expr, $idx:expr $(,)?) => {{ $crate::intrinsics::simd::simd_extract($x, const { $idx }) }};
    ($x:expr, $idx:expr, $ty:ty $(,)?) => {{ $crate::intrinsics::simd::simd_extract::<_, $ty>($x, const { $idx }) }};
}

#[inline]
#[target_feature(enable = "sse")]
#[cfg_attr(test, assert_instr(unpckhps))]
#[stable(feature = "simd_x86", since = "1.27.0")]
#[rustc_const_unstable(feature = "stdarch_const_x86", issue = "149298")]
pub const fn _mm_unpackhi_ps(a: __m128, b: __m128) -> __m128 {
    unsafe { simd_shuffle!(a, b, [2, 6, 3, 7]) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_shuffle(a: __m128, b: __m128) -> __m128 {
    unsafe { _mm_unpackhi_ps(a, b) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_double_shuffle(a: Doubles, b: Doubles) -> Doubles {
    unsafe { simd_shuffle!(a, b, [3, 0]) }
}

const CONSTANT_SHUFFLE: __m128 = unsafe {
    _mm_unpackhi_ps(__m128([0.5, 1.0, 2.0, 4.0]), __m128([8.0, 16.0, 32.0, 64.0]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_shuffle() -> __m128 { CONSTANT_SHUFFLE }

#[inline]
#[target_feature(enable = "sse2")]
#[stable(feature = "simd_x86", since = "1.27.0")]
#[rustc_const_unstable(feature = "stdarch_const_x86", issue = "149298")]
pub const fn _mm_cvtsd_f64(a: __m128d) -> f64 {
    unsafe { simd_extract!(a, 0) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_replace_low(a: Doubles, b: Doubles) -> Doubles {
    unsafe { simd_insert!(a, 0, _mm_cvtsd_f64(b)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fixed_lane(a: Words) -> i32 {
    unsafe { simd_extract(a, 1) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_replace_word(a: Words, index: u32, word: i32) -> Words {
    unsafe { simd_insert_dyn(a, index, word) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_get_word(a: Words, index: u32) -> i32 {
    unsafe { simd_extract_dyn(a, index) }
}

const REPLACED_LANE: u32 = 2;
#[rustc_const_unstable(feature = "asm_native_fixture", issue = "none")]
const fn replace_constant_word(index: u32) -> i32 {
    unsafe {
        let a = simd_insert(Words([11, 22, 33, 44]), REPLACED_LANE, 12345);
        simd_extract_dyn(a, index)
    }
}

const REPLACED_WORD: i32 = replace_constant_word(REPLACED_LANE);

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_lane() -> i32 { REPLACED_WORD }

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_arithmetic(a: __m128, b: __m128, c: __m128) -> __m128 {
    unsafe { _mm_mul_ps(_mm_sub_ps(_mm_add_ps(a, b), c), b) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_wrapped_arithmetic(a: Words, b: Words, c: Words) -> Words {
    unsafe { simd_mul(simd_sub(simd_add(a, b), c), b) }
}

const CONSTANT_WORDS: Words = unsafe {
    simd_sub(simd_add(Words([2147483647, 0, 5, 12]), Words([1, 0, 3, 1])), Words([0, 1, 3, 10]))
};

const CONSTANT_FLOATS: __m128 = unsafe {
    _mm_mul_ps(__m128([1.5, 2.0, 0.25, 8.0]), __m128([2.0, 0.5, 8.0, 0.25]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_words() -> Words { CONSTANT_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_floats() -> __m128 { CONSTANT_FLOATS }

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_wide_sums(out: *mut Wide, a: *const Wide, b: *const Wide) {
    unsafe { *out = simd_add(*a, *b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_float_masks(a: __m128, b: __m128, out: *mut [Words; 6]) {
    unsafe {
        *out = [simd_eq(a, b), simd_ne(a, b), simd_lt(a, b),
                simd_le(a, b), simd_gt(a, b), simd_ge(a, b)];
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_double_mask(a: Doubles, b: Doubles) -> DoubleWords {
    unsafe { simd_le(a, b) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_signed_mask(a: Words, b: Words) -> Words {
    unsafe { simd_lt(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_unsigned_mask(out: *mut Wide, a: *const Wide, b: *const Wide) {
    unsafe { *out = simd_gt(*a, *b) }
}

const CONSTANT_MASK: Words = unsafe {
    simd_ne(__m128([1.0, 0.0, 4.0, 6.0]), __m128([0.0, 0.0, 4.0, 7.0]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_mask() -> Words { CONSTANT_MASK }

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_select_floats(mask: Words, yes: __m128, no: __m128) -> __m128 {
    unsafe { simd_select(mask, yes, no) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_select_with_byte_mask(mask: *const ByteMask, yes: __m128, no: __m128) -> __m128 {
    unsafe { simd_select(*mask, yes, no) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_select_max(a: Words, b: Words) -> Words {
    unsafe { simd_imax(a, b) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_select_min(a: Words, b: Words) -> Words {
    unsafe { simd_imin(a, b) }
}

const SELECTED_WORDS: Words = unsafe {
    simd_select(ByteMask([255, 0, 0, 255]), Words([11, 22, 33, 44]), Words([55, 66, 77, 88]))
};

const MINIMUM_WORDS: Words = unsafe { simd_imin(Words([1, 22, 0, 8]), Words([4, 9, 1, 5])) };

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_select() -> Words { SELECTED_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_min() -> Words { MINIMUM_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_select_packed_floats(mask: i8, yes: __m128, no: __m128) -> __m128 {
    unsafe { simd_select_bitmask(mask, yes, no) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_select_packed_array(
    out: *mut TenWords, mask: *const [u8; 2], yes: *const TenWords, no: *const TenWords,
) {
    unsafe { *out = simd_select_bitmask(*mask, *yes, *no) }
}

const PACKED_WORDS: Words = unsafe {
    simd_select_bitmask(0xfff5_u16, Words([1, 2, 3, 4]), Words([11, 12, 13, 14]))
};

const ARRAY_PACKED_WORDS: Words = unsafe {
    simd_select_bitmask([0xfa_u8], Words([1, 2, 3, 4]), Words([11, 12, 13, 14]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_select_packed() -> Words { PACKED_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_select_packed_array() -> Words { ARRAY_PACKED_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_xor_floats(a: __m128, b: __m128) -> __m128 {
    unsafe { _mm_xor_ps(a, b) }
}

const SET: i32 = 0xffff_ffff_u32 as i32;
const XOR_WORDS: Words = unsafe {
    simd_xor(Words([0, SET, 123, 0xffff_ff00_u32 as i32]), Words([SET, 1, 7, 255]))
};
const MASK_ANY: bool = unsafe { simd_reduce_any(ByteMask([0, 0, 0, 255])) };
const MASK_ALL: bool = unsafe { simd_reduce_all(Words([SET, SET, SET, 0])) };

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_xor() -> Words { XOR_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_reduce_bytes(mask: ByteFlags, full: ByteFlags) -> bool {
    unsafe { simd_reduce_any(mask) && simd_reduce_all(full) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_reduce_words(mask: Words, full: Words) -> bool {
    unsafe { simd_reduce_any(mask) && simd_reduce_all(full) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_mask_checks() -> bool {
    if MASK_ALL { false } else { MASK_ANY }
}

const TEN_FLAGS: TenWords = TenWords([SET, 0, SET, 0, 0, 0, 0, SET, SET, 0]);
const WIDE_PACKED_MASK: u32 = unsafe { simd_bitmask(TEN_FLAGS) };
const ARRAY_PACKED_MASK: [u8; 2] = unsafe { simd_bitmask(TEN_FLAGS) };

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_pack_mask(mask: *const TenWords) -> u16 {
    unsafe { simd_bitmask(*mask) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_pack_constant_mask(out: *mut [u8; 2]) -> u32 {
    unsafe { *out = ARRAY_PACKED_MASK };
    WIDE_PACKED_MASK
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_negate_words(value: Words) -> Words {
    unsafe { simd_neg(value) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_negate_floats(value: __m128) -> __m128 {
    unsafe { simd_neg(value) }
}

const NEGATED_WORDS: Words = unsafe {
    simd_neg(Words([0x8000_0000_u32 as i32, 5, 0xffff_fffc_u32 as i32, 0]))
};

const NEGATED_DOUBLES: Doubles = unsafe { simd_neg(Doubles([0.0, 1.5])) };

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_negate_words() -> Words { NEGATED_WORDS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_negate_doubles() -> Doubles { NEGATED_DOUBLES }

#[unsafe(no_mangle)]
pub extern "C" fn rg_splat_float(value: f32) -> __m128 { unsafe { simd_splat(value) } }

#[unsafe(no_mangle)]
pub extern "C" fn rg_splat_double(value: f64) -> Doubles { unsafe { simd_splat(value) } }

#[unsafe(no_mangle)]
pub extern "C" fn rg_abs_floats(value: __m128) -> __m128 { unsafe { simd_fabs(value) } }

#[unsafe(no_mangle)]
pub extern "C" fn rg_abs_doubles(value: Doubles) -> Doubles { unsafe { simd_fabs(value) } }

const SPLATTED_ZERO: __m128 = unsafe { simd_splat(transmute::<u32, f32>(0x8000_0000)) };
const ABS_DOUBLES: Doubles = unsafe { simd_fabs(simd_neg(Doubles([0.0, 1.5]))) };

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_splat() -> __m128 { SPLATTED_ZERO }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_abs() -> Doubles { ABS_DOUBLES }

#[unsafe(no_mangle)]
pub extern "C" fn rg_fold_bits(input: Words) -> Words {
    unsafe {
        Words([
            simd_reduce_and(input),
            simd_reduce_or(input),
            simd_reduce_xor(input),
            0,
        ])
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fold_integer_sum(input: Words, seed: i32) -> i32 {
    unsafe { simd_reduce_add_ordered(input, seed) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fold_integer_product(input: Words, seed: i32) -> i32 {
    unsafe { simd_reduce_mul_ordered(input, seed) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fold_float_sum(input: __m128, seed: f32) -> f32 {
    unsafe { simd_reduce_add_ordered(input, seed) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fold_double_product(input: Doubles, seed: f64) -> f64 {
    unsafe { simd_reduce_mul_ordered(input, seed) }
}

const REDUCED_BITS: Words = unsafe {
    Words([
        simd_reduce_and(Words([15, 14, 10, 6])),
        simd_reduce_or(Words([15, 14, 10, 6])),
        simd_reduce_xor(Words([15, 14, 10, 6])),
        simd_reduce_mul_ordered(Words([2147483647, 2, 3, 1]), 5),
    ])
};
const REDUCED_FLOAT: f32 = unsafe { simd_reduce_add_ordered(__m128([1.0e20, 1.0, transmute::<u32, f32>(0xe0ad_78ec), 3.0]), 2.0) };
const REDUCED_DOUBLE: f64 = unsafe { simd_reduce_mul_ordered(Doubles([0.5, 4.0]), 2.0) };

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_fold_bits() -> Words { REDUCED_BITS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_fold_float() -> f32 { REDUCED_FLOAT }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_fold_double() -> f64 { REDUCED_DOUBLE }

#[unsafe(no_mangle)]
pub extern "C" fn rg_narrow_and_sign_extend(value: Words) -> Words {
    unsafe { simd_cast(simd_cast::<Words, SmallWords>(value)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_integers_to_float(value: Words) -> __m128 {
    unsafe { simd_cast(value) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_to_integers(value: __m128) -> Words {
    unsafe { simd_cast(value) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_to_unsigned_bits(value: __m128) -> Words {
    unsafe { simd_cast(simd_cast::<__m128, UnsignedWords>(value)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_saturating_float_cast(value: __m128) -> Words {
    unsafe { simd_as(value) }
}

const UNSIGNED_FLOAT_CAST: Words = unsafe {
    simd_cast(simd_cast::<__m128, UnsignedWords>(__m128([
        transmute::<u32, f32>(0xbf00_0000), 5.75, 4294967040.0, 0.0,
    ])))
};
const SATURATING_FLOAT_CAST: Words = unsafe {
    simd_as(__m128([
        transmute::<u32, f32>(0x7fc0_1234),
        transmute::<u32, f32>(0x7f80_0000),
        transmute::<u32, f32>(0xff80_0000),
        3.75,
    ]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_unsigned_cast() -> Words { UNSIGNED_FLOAT_CAST }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_saturating_cast() -> Words { SATURATING_FLOAT_CAST }

#[unsafe(no_mangle)]
pub extern "C" fn rg_extrema(input: Words) -> Words {
    unsafe {
        Words([
            simd_reduce_min(input),
            simd_reduce_max(input),
            simd_reduce_min::<UnsignedWords, u32>(simd_cast(input)) as i32,
            simd_reduce_max::<UnsignedWords, u32>(simd_cast(input)) as i32,
        ])
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_unordered_reductions(input: Words) -> Words {
    unsafe { Words([simd_reduce_add_unordered(input), simd_reduce_mul_unordered(input), 0, 0]) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_unordered_float_sum(input: __m128) -> f32 {
    unsafe { simd_reduce_add_unordered(input) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_unordered_double_product(input: Doubles) -> f64 {
    unsafe { simd_reduce_mul_unordered(input) }
}

const EXTREMA: Words = unsafe {
    Words([
        simd_reduce_min(Words([4294967295u32 as i32, 1, 4294967294u32 as i32, 4])),
        simd_reduce_max(Words([4294967295u32 as i32, 1, 4294967294u32 as i32, 4])),
        simd_reduce_min::<UnsignedWords, u32>(UnsignedWords([4294967295, 1, 4294967294, 4])) as i32,
        simd_reduce_max::<UnsignedWords, u32>(UnsignedWords([4294967295, 1, 4294967294, 4])) as i32,
    ])
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_extrema() -> Words { EXTREMA }

#[unsafe(no_mangle)]
pub extern "C" fn rg_saturating_add(x: Words, y: Words) -> Words {
    unsafe { simd_saturating_add(x, y) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_saturating_sub(x: Words, y: Words) -> Words {
    unsafe { simd_saturating_sub(x, y) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_saturating_unsigned_add(x: Words, y: Words) -> Words {
    unsafe { simd_cast(simd_saturating_add::<UnsignedWords>(simd_cast(x), simd_cast(y))) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_saturating_unsigned_sub(x: Words, y: Words) -> Words {
    unsafe { simd_cast(simd_saturating_sub::<UnsignedWords>(simd_cast(x), simd_cast(y))) }
}

const SATURATING_SUB: Words = unsafe {
    simd_saturating_sub(
        Words([2147483647, 2147483648u32 as i32, 5, 4294967291u32 as i32]),
        Words([4294967295u32 as i32, 1, 4294967293u32 as i32, 3]),
    )
};

const SATURATING_UNSIGNED_ADD: Words = unsafe {
    simd_cast(simd_saturating_add(UnsignedWords([4294967295, 0, 3, 8]), UnsignedWords([1, 4, 5, 6])))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_saturating_sub() -> Words { SATURATING_SUB }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_saturating_unsigned_add() -> Words { SATURATING_UNSIGNED_ADD }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_gather<T, U, V>(values: T, pointers: U, mask: V) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_scatter<T, U, V>(values: T, pointers: U, mask: V);

#[repr(simd)]
struct GatherPointers([*const i32; 4]);

#[repr(simd)]
struct ScatterPointers([*mut i32; 4]);

#[unsafe(no_mangle)]
pub extern "C" fn rg_masked_memory(a: *mut i32, b: *mut i32) -> Words {
    unsafe {
        let gathered = simd_gather(
            Words([8, 17, 31, 51]),
            GatherPointers([a as *const i32, 0usize as *const i32, b as *const i32, 0usize as *const i32]),
            Words([SET, 0, SET, 0]),
        );
        simd_scatter(
            Words([17, 5, 23, 31]),
            ScatterPointers([a, 0usize as *mut i32, a, b]),
            Words([SET, 0, SET, SET]),
        );
        gathered
    }
}

const MASKED_MEMORY: Words = unsafe {
    let mut word = 13i32;
    let pointer = &raw mut word;
    let gathered = simd_gather(
        Words([8, 17, 31, 51]),
        GatherPointers([pointer as *const i32, 0usize as *const i32, 0usize as *const i32, 0usize as *const i32]),
        Words([SET, 0, 0, 0]),
    );
    simd_scatter(
        Words([17, 5, 23, 31]),
        ScatterPointers([pointer, 0usize as *mut i32, pointer, 0usize as *mut i32]),
        Words([SET, 0, SET, 0]),
    );
    simd_insert(gathered, 3, word)
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_masked_memory() -> Words { MASKED_MEMORY }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_shl<T>(values: T, counts: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_shr<T>(values: T, counts: T) -> T;

#[unsafe(no_mangle)]
pub extern "C" fn rg_shift_left(values: Words, counts: Words) -> Words {
    unsafe { simd_shl(values, counts) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_shift_signed_right(values: Words, counts: Words) -> Words {
    unsafe { simd_shr(values, counts) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_shift_unsigned_right(values: Words, counts: Words) -> Words {
    unsafe { simd_cast(simd_shr::<UnsignedWords>(simd_cast(values), simd_cast(counts))) }
}

const SHIFTED_WORDS: Words = unsafe {
    let counts = Words([1, 1, 3, 31]);
    simd_shr(simd_shl(Words([1, 2147483647, 1, 1]), counts), counts)
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_shifted_words() -> Words { SHIFTED_WORDS }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_div<T>(numerators: T, denominators: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_rem<T>(numerators: T, denominators: T) -> T;

#[unsafe(no_mangle)]
pub extern "C" fn rg_divided_words(numerators: Words, denominators: Words) -> Words {
    unsafe { simd_div(numerators, denominators) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_word_remainders(numerators: Words, denominators: Words) -> Words {
    unsafe { simd_rem(numerators, denominators) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_unsigned_division(numerators: Words, denominators: Words) -> Words {
    unsafe { simd_cast(simd_div::<UnsignedWords>(simd_cast(numerators), simd_cast(denominators))) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_unsigned_remainders(numerators: Words, denominators: Words) -> Words {
    unsafe { simd_cast(simd_rem::<UnsignedWords>(simd_cast(numerators), simd_cast(denominators))) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_divided_floats(numerators: __m128, denominators: __m128) -> __m128 {
    unsafe { simd_div(numerators, denominators) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_remainders(numerators: __m128, denominators: __m128) -> __m128 {
    unsafe { simd_rem(numerators, denominators) }
}

const CONST_WORD_REMAINDERS: Words = unsafe {
    simd_rem(
        simd_div(Words([9, 4294967287u32 as i32, 29, 11]), Words([2, 2, 3, 3])),
        Words([3, 3, 5, 10]),
    )
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_word_remainders() -> Words { CONST_WORD_REMAINDERS }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_ctlz<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_cttz<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_ctpop<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_bswap<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_bitreverse<T>(value: T) -> T;

#[unsafe(no_mangle)]
pub extern "C" fn rg_lane_bits(out: *mut [Words; 5], input: Words) {
    unsafe {
        *out = [
            simd_ctlz(input),
            simd_cttz(input),
            simd_ctpop(input),
            simd_bswap(input),
            simd_bitreverse(input),
        ];
    }
}

const REARRANGED_BITS: Words = unsafe {
    simd_bitreverse(simd_bswap(Words([1, 256, 32768, 2147483648u32 as i32])))
};

const COUNTED_BITS: Words = unsafe {
    simd_ctlz(simd_cttz(simd_ctpop(Words([0, 2147483648u32 as i32, 0x01020304, SET]))))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_rearranged_bits() -> Words { REARRANGED_BITS }

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_counted_bits() -> Words { COUNTED_BITS }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_funnel_shl<T>(high: T, low: T, count: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_funnel_shr<T>(high: T, low: T, count: T) -> T;

#[unsafe(no_mangle)]
pub extern "C" fn rg_funnel_left(high: Words, low: Words, count: Words) -> Words {
    unsafe { simd_funnel_shl(high, low, count) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_funnel_right(high: Words, low: Words, count: Words) -> Words {
    unsafe { simd_funnel_shr(high, low, count) }
}

const FUNNEL_SHIFTED: Words = unsafe {
    let low = Words([5, 6, 7, 8]);
    let counts = Words([0, 1, 31, 4]);
    simd_funnel_shr(simd_funnel_shl(Words([1, 2, 3, 4]), low, counts), low, counts)
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_funnel_shifted() -> Words { FUNNEL_SHIFTED }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_ceil<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_floor<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_round<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_round_ties_even<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_trunc<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_fsqrt<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_fsin<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_fcos<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_fexp<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_fexp2<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_flog<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_flog2<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_flog10<T>(value: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_fma<T>(left: T, right: T, addend: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_relaxed_fma<T>(left: T, right: T, addend: T) -> T;

#[unsafe(no_mangle)]
pub extern "C" fn rg_round_lanes(out: *mut [__m128; 5], value: __m128) {
    unsafe {
        *out = [
            simd_ceil(value),
            simd_floor(value),
            simd_round(value),
            simd_round_ties_even(value),
            simd_trunc(value),
        ];
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_float_math_lanes(out: *mut [__m128; 8], zero: __m128, powers: __m128) {
    unsafe {
        *out = [
            simd_fsqrt(__m128([4.0, 9.0, 16.0, 25.0])),
            simd_fsin(zero),
            simd_fcos(zero),
            simd_fexp(zero),
            simd_fexp2(__m128([0.0, 1.0, 2.0, 4.0])),
            simd_flog(__m128([1.0, 1.0, 1.0, 1.0])),
            simd_flog2(powers),
            simd_flog10(__m128([1.0, 10.0, 100.0, 1000.0])),
        ];
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_fused_lanes(left: __m128, right: __m128, addend: __m128) -> __m128 {
    unsafe { simd_fma(left, right, addend) }
}

const CONST_EVEN: __m128 = unsafe {
    let halves = simd_cast::<Words, __m128>(Words([2, 2, 0, 0]));
    simd_round_ties_even(simd_fma(halves, __m128([1.0, 1.0, 1.0, 1.0]), __m128([0.5, 1.5, 0.5, 1.5])))
};

const CONST_MUL_ADD: __m128 = unsafe {
    simd_relaxed_fma(__m128([1.0, 2.0, 3.0, 4.0]), __m128([2.0, 2.0, 2.0, 2.0]), CONST_EVEN)
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_round_lanes() -> __m128 { CONST_MUL_ADD }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_minimum_number_nsz<T>(left: T, right: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_maximum_number_nsz<T>(left: T, right: T) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_carryless_mul<T>(left: T, right: T) -> T;

#[unsafe(no_mangle)]
pub extern "C" fn rg_minimum_number(left: __m128, right: __m128) -> __m128 {
    unsafe { simd_minimum_number_nsz(left, right) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_maximum_number(left: __m128, right: __m128) -> __m128 {
    unsafe { simd_maximum_number_nsz(left, right) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_carryless_words(left: Words, right: Words) -> Words {
    unsafe { simd_carryless_mul(left, right) }
}

const NUMERIC_EXTREMA: Doubles = unsafe {
    let s_nan = transmute::<u64, f64>(0x7ff0_0000_0000_0001);
    let q_nan = transmute::<u64, f64>(0x7ff8_0000_0000_0001);
    let minus_three = transmute::<u64, f64>(0xc008_0000_0000_0000);
    let high = simd_maximum_number_nsz(Doubles([s_nan, minus_three]), Doubles([2.0, q_nan]));
    simd_minimum_number_nsz(high, Doubles([3.0, 1.0]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_numeric_extrema() -> Doubles { NUMERIC_EXTREMA }

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_arith_offset<T, U>(pointers: T, displacements: U) -> T;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_cast_ptr<T, U>(pointers: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub unsafe fn simd_expose_provenance<T, U>(pointers: T) -> U;

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_with_exposed_provenance<T, U>(addresses: T) -> U;

#[repr(simd)]
struct BytePointers([*const u8; 4]);

#[repr(simd)]
struct UnsignedOffsets([usize; 4]);

#[repr(simd)]
struct SignedOffsets([isize; 4]);

#[unsafe(no_mangle)]
pub extern "C" fn rg_offset_addresses(base: *const i32) -> Words {
    unsafe {
        let moved = simd_arith_offset(
            GatherPointers([base, base, base, base]),
            SignedOffsets([2, 0xffff_ffff_ffff_ffff_u64 as isize, 0, 1]),
        );
        let exposed: UnsignedOffsets = simd_expose_provenance(moved);
        let recovered: GatherPointers = simd_with_exposed_provenance(exposed);
        let bytes: BytePointers = simd_cast_ptr(recovered);
        let words: GatherPointers = simd_cast_ptr(bytes);
        simd_gather(Words([0, 0, 0, 0]), words, Words([SET, SET, SET, SET]))
    }
}

const CONST_OFFSET_ADDRESSES: Words = unsafe {
    let data = [17i32, 19, 23, 29];
    let base = (&raw const data) as *const i32;
    let moved = simd_arith_offset(
        GatherPointers([base, base, base, base]),
        UnsignedOffsets([3, 1, 0, 2]),
    );
    let bytes: BytePointers = simd_cast_ptr(moved);
    let words: GatherPointers = simd_cast_ptr(bytes);
    let null: GatherPointers = simd_with_exposed_provenance(UnsignedOffsets([0, 0, 0, 0]));
    let fallback = simd_gather(Words([41, 43, 47, 53]), null, Words([0, 0, 0, 0]));
    simd_gather(fallback, words, Words([SET, SET, SET, SET]))
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_offset_addresses() -> Words { CONST_OFFSET_ADDRESSES }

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

#[rustc_intrinsic]
#[rustc_nounwind]
pub const unsafe fn simd_masked_store<V, U, T, const ALIGN: SimdAlign>(mask: V, ptr: U, val: T);

#[unsafe(no_mangle)]
pub extern "C" fn rg_contiguous_memory(base: *mut i32) -> Words {
    unsafe {
        let result = simd_masked_load::<Words, *const i32, Words, {SimdAlign::Vector}>(
            Words([SET, 0, SET, 0]),
            base as *const i32,
            Words([8, 17, 31, 51]),
        );
        simd_masked_store::<Words, *mut i32, Words, {SimdAlign::Element}>(
            Words([0, SET, 0, SET]),
            base,
            Words([17, 5, 23, 31]),
        );
        result
    }
}

#[repr(C, packed)]
struct PackedWords(u8, [i32; 4]);

const CONST_CONTIGUOUS: Words = unsafe {
    let mut packed = PackedWords(0, [3, 5, 7, 11]);
    let base = (&raw mut packed.1) as *mut i32;
    let result = simd_masked_load::<Words, *const i32, Words, {SimdAlign::Unaligned}>(
        Words([0, SET, SET, 0]),
        base as *const i32,
        Words([23, 29, 31, 37]),
    );
    simd_masked_store::<Words, *mut i32, Words, {SimdAlign::Unaligned}>(
        Words([SET, 0, 0, SET]),
        base,
        Words([19, 41, 43, 53]),
    );
    simd_masked_load::<Words, *const i32, Words, {SimdAlign::Unaligned}>(
        Words([SET, 0, 0, SET]), base as *const i32, result,
    )
};

#[unsafe(no_mangle)]
pub extern "C" fn rg_const_contiguous_memory() -> Words { CONST_CONTIGUOUS }

impl<T: Copy, const N: usize> Clone for [T; N] {
    fn clone(&self) -> Self { *self }
}
impl<T: Copy, const N: usize> Copy for [T; N] {}
impl Clone for __m128 { fn clone(&self) -> Self { *self } }
impl Copy for __m128 {}
impl Clone for Words { fn clone(&self) -> Self { *self } }
impl Copy for Words {}
impl Clone for Wide { fn clone(&self) -> Self { *self } }
impl Copy for Wide {}
impl Clone for u8 { fn clone(&self) -> Self { *self } }
impl Copy for u8 {}
impl Clone for ByteMask { fn clone(&self) -> Self { *self } }
impl Copy for ByteMask {}
impl Clone for TenWords { fn clone(&self) -> Self { *self } }
impl Copy for TenWords {}

// The independent no_core oracle can lower floating remainder to libm.
#[cfg(rustc_oracle)]
#[link(name = "m")]
unsafe extern "C" {}

unsafe extern "C" {
    fn rg_observe_arithmetic();
    safe fn host_rotate_vector_union(value: VectorUnion) -> VectorUnion;
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_rotate_vector_union(value: VectorUnion) -> VectorUnion {
    host_rotate_vector_union(value)
}

fn main() {
    unsafe { rg_observe_arithmetic() }
}

#[repr(simd)]
pub struct LongWords([i32; 256]);
impl Clone for LongWords { fn clone(&self) -> Self { *self } }
impl Copy for LongWords {}

#[repr(simd)]
pub struct LongPointers([*mut i32; 256]);
impl Clone for LongPointers { fn clone(&self) -> Self { *self } }
impl Copy for LongPointers {}

#[repr(simd)]
struct LongReadPointers([*const i32; 256]);

#[repr(simd)]
struct LongAddresses([usize; 256]);

impl Clone for isize { fn clone(&self) -> Self { *self } }
impl Copy for isize {}

#[repr(simd)]
pub struct LongOffsets([isize; 256]);
impl Clone for LongOffsets { fn clone(&self) -> Self { *self } }
impl Copy for LongOffsets {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_memory(
    gathered: *mut LongWords, loaded: *mut LongWords, contiguous: *mut i32,
    pointers: *const LongPointers, offsets: *const LongOffsets,
    values: *const LongWords, masks: *const LongWords,
) {
    unsafe {
        let moved = simd_arith_offset(*pointers, *offsets);
        let addresses: LongAddresses = simd_expose_provenance(moved);
        let recovered: LongPointers = simd_with_exposed_provenance(addresses);
        let reads: LongReadPointers = simd_cast_ptr(recovered);
        *gathered = simd_gather(*values, reads, *masks);
        simd_scatter(*values, recovered, *masks);
        *loaded = simd_masked_load::<LongWords, *const i32, LongWords, {SimdAlign::Vector}>(
            *masks, contiguous as *const i32, *values,
        );
        simd_masked_store::<LongWords, *mut i32, LongWords, {SimdAlign::Element}>(
            *masks, contiguous, *values,
        );
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_lanes(output: *mut LongWords, a: *const LongWords, b: *const LongWords) {
    unsafe { *output = simd_add(*a, *b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_bits(output: *mut LongWords, input: *const LongWords, bits: i32) {
    unsafe { *output = simd_xor(simd_neg(*input), simd_splat(bits)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_select(
    selected: *mut LongWords,
    selected_packed: *mut LongWords,
    packed: *mut [u8; 32],
    first: *const LongWords,
    second: *const LongWords,
) {
    unsafe {
        let first = *first;
        let second = *second;
        let mask: LongWords = simd_lt(first, second);
        let bits: [u8; 32] = simd_bitmask(mask);
        *selected = simd_select(mask, first, second);
        *selected_packed = simd_select_bitmask(bits, first, second);
        *packed = bits;
    }
}

#[repr(simd)]
pub struct LongFloats([f32; 256]);
impl Clone for LongFloats { fn clone(&self) -> Self { *self } }
impl Copy for LongFloats {}

#[repr(simd)]
pub struct LongShorts([i16; 256]);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_cast(
    narrow: *mut LongShorts, saturated: *mut LongWords,
    integers: *const LongWords, floats: *const LongFloats,
) {
    unsafe {
        *narrow = simd_cast(*integers);
        *saturated = simd_as(*floats);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_sqrt(output: *mut LongFloats, input: *const LongFloats) {
    unsafe { *output = simd_fsqrt(*input) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_funnel(
    output: *mut LongWords, high: *const LongWords, low: *const LongWords, count: *const LongWords,
) {
    unsafe { *output = simd_funnel_shl(*high, *low, *count) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_long_reduce(output: *mut [i32; 6], source: *const LongWords) {
    unsafe {
        let source = *source;
        let positive: LongWords = simd_gt(source, simd_splat(0));
        *output = [
            simd_reduce_add_ordered(source, 17),
            simd_reduce_min(source),
            simd_reduce_max(source),
            simd_reduce_any(positive) as i32,
            simd_reduce_all(positive) as i32,
            simd_reduce_xor(source),
        ];
    }
}
