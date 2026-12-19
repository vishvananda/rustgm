const UNINIT: *mut u8 = 1 as *mut u8;
const NULL: *mut u8 = 0 as *mut u8;
// Address constants never make a match exhaustive.
fn classify(pointer: *mut u8) -> u8 {
    match pointer {
        UNINIT => 1,
        NULL => 2,
    }
}
fn main() {
    let _ = classify(0 as *mut u8);
}
