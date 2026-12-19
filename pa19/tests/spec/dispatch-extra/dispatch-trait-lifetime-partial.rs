// Lifetimes are inferred only when the path omits all of them. Writing one
// of the trait's two lifetimes is an arity error.
trait A<'a, 'b, T> {
    fn f(self, x: &'a T, y: &'b T) -> &'a T;
}
impl<'a, 'b> A<'a, 'b, u16> for u8 {
    fn f(self, x: &'a u16, _y: &'b u16) -> &'a u16 {
        x
    }
}
fn g<'c>(x: &'c u16) -> &'c u16 {
    A::<'c, u16>::f(3u8, x, x)
}
fn main() {
    let x = 7u16;
    let _ = g(&x);
}
