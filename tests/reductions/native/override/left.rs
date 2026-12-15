#![feature(no_core)]
#![no_core]
extern crate base;
#[unsafe(no_mangle)] pub extern "C" fn left()->u8 { <u8 as base::Overridable>::select(1,7) } fn main(){}