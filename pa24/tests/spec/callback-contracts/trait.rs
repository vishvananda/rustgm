trait Valid<'a> {}
impl Valid<'static> for u8 {}
struct Slot<'a, T: Valid<'a>>(&'a u8, T);

fn check<'a>(_: &'a u8) {
    let unused = |_: Slot<'a, u8>| {};
}

fn main() {
    let byte = 7;
    check(&byte);
}
