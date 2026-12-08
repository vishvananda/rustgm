#![feature(no_core, lang_items, link_llvm_intrinsics)]
#![no_core]
#![allow(internal_features, dead_code)]

#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}

unsafe extern "C" {
    #[link_name = "llvm.x86.sse2.pause"]
    fn pause();

    #[link_name = "llvm.x86.xtest"]
    fn transaction_active() -> i32;

    #[cfg(target_arch = "aarch64")]
    #[link_name = "llvm.x86.sse2.lfence"]
    fn inactive();

    fn ordinary_foreign_symbol();
}
