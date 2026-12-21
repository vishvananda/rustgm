fn check(x: &mut u8) {
    let loan = &*x;
    let mut capture = || { let _: &mut u8 = x; };
    capture();
    let saved = *loan;
}
fn main() {}
