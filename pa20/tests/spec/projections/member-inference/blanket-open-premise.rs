fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct Big(u8);
trait Make {
    fn make(seed: u8) -> Self;
}
impl Make for Big {
    fn make(seed: u8) -> Self {
        Big(seed)
    }
}
impl Make for u8 {
    fn make(seed: u8) -> Self {
        seed + 1
    }
}
fn make<T: Make>(seed: u8) -> T {
    T::make(seed)
}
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
fn take<I: IntoSource<Item = Big>>(source: I) -> u8 {
    source.into_next().0
}
fn main() {
    // Through the blanket impl, `Wrap`'s `B` is the normal form of its
    // premise, the open result of `make`, which the bound then fixes.
    check(take(Wrap((make(5),))) == 5);
}
