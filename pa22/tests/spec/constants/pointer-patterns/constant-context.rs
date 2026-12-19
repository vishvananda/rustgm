const UNINIT: *mut u8 = 1 as *mut u8;
// Testing a raw-pointer constant compares addresses, which const evaluation
// cannot do, as for `==` on raw pointers.
const ONE: u8 = match 1 as *mut u8 {
    UNINIT => 1,
    _ => 2,
};
fn main() {
    let _ = ONE;
}
