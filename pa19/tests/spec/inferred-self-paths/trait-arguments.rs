// The trait's own arguments are inferred along with Self.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Conv<T> {
    fn conv(t: T) -> Self;
}
impl Conv<u16> for u8 {
    fn conv(t: u16) -> Self {
        t as u8
    }
}
fn take(x: u8) -> u8 {
    x
}
fn main() {
    check(take(<_>::conv(9u16)) == 9);
}
