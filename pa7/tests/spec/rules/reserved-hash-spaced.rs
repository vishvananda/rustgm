macro_rules! recognize { ($($x:tt)*) => { 9u8 }; }
fn value() -> u8 { recognize!(tag #id) }
fn main() { let result = value(); }
