// The same comparison with the pointer in a local and a reference to a local.
fn same(pointer: *const u8, value: &u8) -> bool {
    pointer == value
}
fn check(ok: bool) {
    let _ = 1 / (ok as u8);
}
fn main() {
    let a = 1u8;
    let b = 2u8;
    check(same(&a, &a));
    check(!same(&a, &b));
}
