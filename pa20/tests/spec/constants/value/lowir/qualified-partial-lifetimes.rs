// Lifetimes are inferred only when the path omits all of them. Writing one
// of the trait's two lifetimes is an arity error.
trait A<'a, 'b, T> {
    const C: u8;
}
impl<'a, 'b> A<'a, 'b, u16> for u8 {
    const C: u8 = 7;
}
fn main() {
    let _ = <u8 as A<'static, u16>>::C;
}
