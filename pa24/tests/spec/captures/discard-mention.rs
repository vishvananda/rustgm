fn check(x: &mut u8) {
    let loan = &*x;
    let mut capture = || { let _ = x; };
    capture();
    let saved = *loan;
}
fn main() {}
