use crate::arch::asm;
#[lang = "freeze"]
pub unsafe auto trait Freeze {}

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{}

impl<T> Clone for *const T { fn clone(&self) -> Self { *self } }
impl<T> Copy for *const T {}
impl Clone for u8 { fn clone(&self) -> Self { *self } }
impl Copy for u8 {}
impl Clone for f16 { fn clone(&self) -> Self { *self } }
impl Copy for f16 {}
impl<T: Copy, const N: usize> Clone for [T; N] { fn clone(&self) -> Self { *self } }
impl<T: Copy, const N: usize> Copy for [T; N] {}
#[repr(simd)]
pub struct __m128h([f16; 8]);
impl Clone for __m128h { fn clone(&self) -> Self { *self } }
impl Copy for __m128h {}
pub type __mmask8 = u8;

// ORIGINAL_vpl
// ORIGINAL_vps
// ORIGINAL__mm_mask_load_sh
// ORIGINAL__mm_maskz_load_sh
// ORIGINAL__mm_mask_store_sh

#[target_feature(enable = "avx512fp16")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp16_merge(src: *const __m128h, k: u8, p: *const f16, out: *mut __m128h) {
    unsafe { *out = _mm_mask_load_sh(*src, k, p) };
}

#[target_feature(enable = "avx512fp16")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp16_zero(k: u8, p: *const f16, out: *mut __m128h) {
    unsafe { *out = _mm_maskz_load_sh(k, p) };
}

#[target_feature(enable = "avx512fp16")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp16_store(src: *const __m128h, k: u8, out: *mut f16) {
    unsafe { _mm_mask_store_sh(out, k, *src) };
}

fn main() {}
