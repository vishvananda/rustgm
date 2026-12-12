#![feature(no_core, lang_items)]
#![no_core]

#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}

pub fn pick<const N: u32>() -> u32 {
    N
}

#[unsafe(no_mangle)]
pub extern "C" fn first() -> u32 {
    pick::<11>()
}
