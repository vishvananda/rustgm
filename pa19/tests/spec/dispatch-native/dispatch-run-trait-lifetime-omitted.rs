// A trait path that writes only the trait's type argument infers the
// lifetime it omits: `A::<u16>::f` takes the caller's `'b`, and
// `Make::<u16>::make` takes its Self from the expected type.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait A<'a, T> {
    fn f(self, x: &'a T) -> &'a T;
}
impl<'a> A<'a, u16> for u8 {
    fn f(self, x: &'a u16) -> &'a u16 {
        x
    }
}
trait Make<'a, T> {
    fn make() -> Self;
}
impl<'a, T> Make<'a, T> for u8 {
    fn make() -> Self {
        7
    }
}
fn g<'b>(x: &'b u16) -> &'b u16 {
    A::<u16>::f(3u8, x)
}
fn main() {
    let x = 7u16;
    check(*g(&x) == 7);
    let y: u8 = Make::<u16>::make();
    check(y == 7);
}
