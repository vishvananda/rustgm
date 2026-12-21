#![feature(no_core, lang_items, rustc_attrs)]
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
#[lang = "clone"]
pub trait Clone: Sized {
    #[lang = "clone_fn"]
    fn clone(&self) -> Self;
}
#[lang = "copy"]
pub trait Copy: Clone {}
impl Clone for u8 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u8 {}

#[diagnostic::on_unimplemented(message = "STABLE {Self}")]
pub trait Need {}
impl Need for u8 {}

pub fn require<T: Need>() -> u8 { 42 }

pub fn promoted<const N: u8>() -> &'static u8 {
    &const { N }
}

#[repr(C)]
struct Bytes(u8, u8);
impl Clone for Bytes {
    fn clone(&self) -> Self { *self }
}
impl Copy for Bytes {}

union Word {
    bits: u16,
    bytes: Bytes,
}

pub const COUNT: usize = {
    let mut value = Word { bits: 0 };
    unsafe {
        let high = &raw mut value.bytes.1;
        *high = 0xab;
        value.bytes.1 as usize
    }
};
