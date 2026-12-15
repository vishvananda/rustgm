#![feature(no_core)]
#![no_core]
extern crate renamed;
#[unsafe(no_mangle)] pub extern "C" fn right()->u8 { <u8 as renamed::Overridable>::select(1,21) } fn main(){}