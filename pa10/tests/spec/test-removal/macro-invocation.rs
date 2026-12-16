#![allow(dead_code, unused_variables)]
#![allow(unused_attributes)]
macro_rules! make { () => { fn retained() -> u8 { 7 } } }
#[test]
make!{}
fn observe() -> u8 { retained() }
fn main() {}
