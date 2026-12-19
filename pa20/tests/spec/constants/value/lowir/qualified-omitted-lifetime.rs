// A qualified constant path that writes only the trait's type argument
// infers the lifetime it omits, as a qualified method path does.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait A<'a, T> {
    const C: u8;
}
impl<'a> A<'a, u16> for u8 {
    const C: u8 = 7;
}
impl<'a> A<'a, u32> for u8 {
    const C: u8 = 9;
}
fn main() {
    check(<u8 as A<u16>>::C == 7);
    check(<u8 as A<u32>>::C == 9);
}
