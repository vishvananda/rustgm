trait Decode<'a> {
    type View;
}
trait Arguments<'a> {
    type Output;
}
impl<'a, T: Decode<'a>> Arguments<'a> for (T,) {
    type Output = (T::View,);
}
trait Invoke<R, A: for<'a> Arguments<'a>> {
    fn invoke(&self, args: <A as Arguments<'_>>::Output) -> R;
}
struct Call;
impl<T: for<'a> Decode<'a>> Invoke<u32, (T,)> for Call {
    fn invoke<'a>(&self, args: (<T as Decode<'static>>::View,)) -> u32 {
        let _ = args;
        42
    }
}
struct Byte;
impl<'a> Decode<'a> for Byte {
    type View = &'a u8;
}
fn main() {
    let n = <Call as Invoke<u32, (Byte,)>>::invoke(&Call, (&0,));
    if n != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
