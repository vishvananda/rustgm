static VALUE: u8 = 7;
// The constant points into an allocation, not to an integer address, so it
// cannot be a pattern.
const ADDRESS: *const u8 = &VALUE as *const u8;
fn classify(pointer: *const u8) -> u8 {
    match pointer {
        ADDRESS => 1,
        _ => 2,
    }
}
fn main() {
    let _ = classify(0 as *const u8);
}
