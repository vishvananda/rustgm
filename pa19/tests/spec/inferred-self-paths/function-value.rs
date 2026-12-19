// The path is a function item value; the expected pointer type decides Self.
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
fn main() {
    let f: fn() -> u8 = <_>::make;
    check(f() == 7);
}
