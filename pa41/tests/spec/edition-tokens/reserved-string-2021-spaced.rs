macro_rules! recognize { ($x:tt $y:tt) => { 9u8 }; }
fn value() -> u8 { recognize!(word "a") }
fn main() { let result = value(); }
