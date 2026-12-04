#![allow(dead_code)]
#[deprecated = "use the new function"]
fn old() -> i32 { 1 }
fn main() { let _ = old(); }
