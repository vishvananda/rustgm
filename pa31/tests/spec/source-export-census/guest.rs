#![feature(no_core, rustc_attrs)]
#![no_core]

extern crate base;

pub type Borrowed<'a> = &'a u32;
pub type Closed = u32;

#[rustc_deprecated_safe_2024(audit_that = "the call satisfies the documented requirements")]
pub unsafe fn audited() {}
