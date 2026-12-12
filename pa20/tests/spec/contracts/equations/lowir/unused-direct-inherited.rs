trait A {
    type Out;
}
trait B: A<Out = u8> {}
trait C: A<Out = u16> {}
fn f<T: B + A<Out = u16>>() {}
fn main() {}
