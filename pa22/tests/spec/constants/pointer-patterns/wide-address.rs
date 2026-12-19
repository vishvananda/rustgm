const ARRAY: *const [u8; 2] = 42usize as *const [u8; 2];
// A slice pointer also carries its length, so it is not an integer address.
const SLICE: *const [u8] = ARRAY;
fn classify(pointer: *const [u8]) -> u8 {
    match pointer {
        SLICE => 1,
        _ => 2,
    }
}
fn main() {
    let _ = classify(ARRAY);
}
