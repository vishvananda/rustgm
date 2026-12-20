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
trait Helper<R, A> {
    fn apply(&self, args: A) -> R;
}
impl<T> Helper<u32, (T,)> for Call {
    fn apply(&self, args: (T,)) -> u32 {
        let _ = args;
        42
    }
}
impl<T, F> Invoke<u32, (T,)> for F
where
    F: for<'a> Helper<u32, (<T as Decode<'a>>::View,)>,
    T: for<'a> Decode<'a>,
{
    fn invoke<'a>(&self, args: (<T as Decode<'a>>::View,)) -> u32 {
        self.apply(args)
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
