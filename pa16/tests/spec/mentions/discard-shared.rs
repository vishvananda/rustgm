fn check(x: &mut u8) { let loan = &*x; let _: &mut u8 = x; let use_loan = *loan; }
fn main() {}
