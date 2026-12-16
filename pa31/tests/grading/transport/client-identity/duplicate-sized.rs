#![feature(no_core, lang_items)]
#![no_core]
#![allow(internal_features)]

extern crate base;

#[lang = "sized"]
pub trait AnotherSized {}
