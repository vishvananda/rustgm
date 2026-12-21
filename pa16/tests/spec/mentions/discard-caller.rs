fn check<'a>(x: &'a mut u8) { let _: &'a mut u8 = x; let moved = x; }
fn main() {}
