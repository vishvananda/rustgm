// `<_>::make()` has an inferred Self. The only trait in scope declaring
// `make` supplies the item, and the argument's type then decides Self.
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
fn take(x: u8) -> u8 {
    x
}
fn main() {
    check(take(<_>::make()) == 7);
    let y: u8 = <_>::make();
    check(y == 7);
}
