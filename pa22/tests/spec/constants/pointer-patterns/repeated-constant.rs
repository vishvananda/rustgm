#![deny(unreachable_patterns)]
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
// Exhaustiveness treats each raw-pointer constant as an opaque value that no
// other pattern except a wildcard covers. The second arm is therefore not
// unreachable, although it can never match.
const UNINIT: *mut u8 = 1 as *mut u8;
const ALSO: *mut u8 = 1 as *mut u8;
fn classify(pointer: *mut u8) -> u8 {
    match pointer {
        UNINIT => 1,
        ALSO => 2,
        _ => 3,
    }
}
fn main() {
    check(classify(1 as *mut u8) == 1);
    check(classify(2 as *mut u8) == 3);
}
