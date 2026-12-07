#![feature(abi_unadjusted, link_llvm_intrinsics, prfchw_target_feature)]
#![allow(internal_features)]

use std::{
    arch::x86_64::{
        _MM_HINT_ET0, _MM_HINT_ET1, _MM_HINT_NTA, _MM_HINT_T0, _MM_HINT_T1, _MM_HINT_T2,
        _mm_prefetch,
    },
    hint::black_box,
    ptr,
};

unsafe extern "unadjusted" {
    #[link_name = "llvm.prefetch.p0"]
    fn cache_hint(address: *const i8, access: i32, locality: i32, cache: i32);
}

#[target_feature(enable = "prfchw")]
unsafe fn write_hint(address: *const i8) {
    unsafe { cache_hint(address, 1, 3, 1) };
}

#[target_feature(enable = "sse")]
fn baseline_hints() {
    let data = black_box([19i8, 41, 83]);
    let address = black_box(data.as_ptr());
    _mm_prefetch::<_MM_HINT_NTA>(address);
    _mm_prefetch::<_MM_HINT_T2>(address);
    _mm_prefetch::<_MM_HINT_T1>(address);
    _mm_prefetch::<_MM_HINT_T0>(address);
    _mm_prefetch::<_MM_HINT_ET1>(address);
    _mm_prefetch::<_MM_HINT_ET0>(address);
    _mm_prefetch::<4>(black_box(ptr::null()));
    _mm_prefetch::<5>(black_box(ptr::null()));
    assert_eq!(black_box(data), [19, 41, 83]);
}

fn main() {
    unsafe { baseline_hints() };
    // Keep the feature-qualified body in the executable for disassembly.
    black_box(write_hint as unsafe fn(*const i8));
    println!("all eight SSE cache hints preserved memory");
}
