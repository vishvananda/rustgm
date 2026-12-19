#![feature(no_core)]
#![no_core]
// `base::declare!` writes `$crate::Inner`, which is `base::Inner` even here,
// where this crate's own `Inner` is `Eq`: the derived `Eq` must reject it.
use base::{Eq, PartialEq, derive};
#[derive(PartialEq, Eq)]
pub struct Inner(pub u8);
base::declare! {
    #[derive(PartialEq, Eq)]
    pub struct Imported
}
