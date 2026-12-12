trait A {
    type Out;
}
trait B: A<Out = u8> {}
trait C: A<Out = u8> {}
fn f<T: B + C>() {}
fn main() {}
