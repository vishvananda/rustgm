trait Source {
    type Item;
    fn next(self) -> Self::Item;
}
trait IntoSource {
    type Item;
    fn into_next(self) -> Self::Item;
}
impl<I: Source> IntoSource for I {
    type Item = I::Item;
    fn into_next(self) -> I::Item {
        self.next()
    }
}
trait Out {
    type Value;
    fn value(self) -> Self::Value;
}
impl<T> Out for (T,) {
    type Value = T;
    fn value(self) -> T {
        self.0
    }
}
struct Wrap<P>(P);
impl<B, P: Out<Value = B>> Source for Wrap<P> {
    type Item = B;
    fn next(self) -> B {
        self.0.value()
    }
}
fn take<I: IntoSource<Item = u16>>(source: I) -> u16 {
    source.into_next()
}
fn main() {
    // The premise's normal form is `u8`, which the bound's `u16` cannot be.
    let _ = take(Wrap((5u8,)));
}
