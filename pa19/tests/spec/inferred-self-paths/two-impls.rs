// Several implementations do not make the path ambiguous: it names
// `Make::make`, and the expected type selects the implementation.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Make {
    fn make() -> Self;
}
impl Make for u8 {
    fn make() -> Self {
        7
    }
}
impl Make for u16 {
    fn make() -> Self {
        300
    }
}
fn wide(x: u16) -> u16 {
    x
}
fn main() {
    check(wide(<_>::make()) == 300);
}
