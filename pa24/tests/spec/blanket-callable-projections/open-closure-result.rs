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
    fn next(&mut self) -> Self::Item;
}
trait IntoSource {
    type Item;
    fn into_next(self) -> Self::Item;
}
impl<I: Source> IntoSource for I {
    type Item = I::Item;
    fn into_next(mut self) -> I::Item {
        self.next()
    }
}
struct Mapped<F> {
    f: F,
    seed: u8,
}
impl<B, F: FnMut(u8) -> B> Source for Mapped<F> {
    type Item = B;
    fn next(&mut self) -> B {
        (self.f)(self.seed)
    }
}
fn take<I: IntoSource<Item = Big>>(source: I) -> u8 {
    source.into_next().0
}
fn main() {
    // The closure's result is still open when the blanket impl's member
    // reaches `Mapped`'s callable premise; the bound then fixes it.
    check(take(Mapped { f: |seed| make(seed), seed: 5 }) == 5);
    check(take(Mapped { f: make, seed: 7 }) == 7);
}
