// Control: a reference to another type does not coerce (rustc E0308).
fn main() {
    let a = 1u8;
    let b = 2u16;
    let p = &a as *const u8;
    let _ = p == &b;
}
