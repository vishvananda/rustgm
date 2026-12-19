// The trait's lifetime, omitted beside a written type argument, is inferred
// and then related to the caller's `'b` through the call.
trait A<'a, T> {
    fn f(self, x: &'a T) -> &'a T;
}
impl<'a> A<'a, u16> for u8 {
    fn f(self, x: &'a u16) -> &'a u16 {
        x
    }
}
fn g<'b>(x: &'b u16) -> &'b u16 {
    A::<u16>::f(3u8, x)
}
fn main() {
    let x = 7u16;
    let _ = g(&x);
}
