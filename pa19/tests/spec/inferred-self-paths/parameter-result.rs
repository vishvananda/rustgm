// Self can settle on a type parameter; its bound proves the selected trait.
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
fn build<T: Make>() -> T {
    <_>::make()
}
fn main() {
    check(build::<u8>() == 7);
}
