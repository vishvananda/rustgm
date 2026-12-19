#![deny(unreachable_patterns)]
const UNINIT: *mut u8 = 1 as *mut u8;
// A wildcard covers every address, so the constant after it is unreachable.
fn classify(pointer: *mut u8) -> u8 {
    match pointer {
        _ => 3,
        UNINIT => 1,
    }
}
fn main() {
    let _ = classify(1 as *mut u8);
}
