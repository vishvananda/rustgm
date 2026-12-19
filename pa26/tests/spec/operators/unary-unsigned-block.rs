// The expectation selects the block's type, and `-` is not defined for an
// unsigned integer.
fn main() {
    let value: u8 = -{ 1 };
    let _ = value;
}
