// Inherent functions belong to a known type; `<_>` has none to search.
struct S(u8);
impl S {
    fn new() -> Self {
        S(3)
    }
}
fn take(s: S) -> u8 {
    s.0
}
fn main() {
    take(<_>::new());
}
