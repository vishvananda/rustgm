struct Array<T> {
    first: T,
}
struct View<T>(T);
trait Producer {
    type Item;
    fn take(self) -> Self::Item;
}
impl<T> Producer for View<T> {
    type Item = T;
    fn take(self) -> T {
        self.0
    }
}
trait Feed {
    type Item;
    type Output: Producer<Item = Self::Item>;
    fn open(self) -> Self::Output;
}
impl<'a, A: 'a> Feed for &'a mut Array<A> {
    type Item = &'a mut A;
    type Output = View<&'a mut A>;
    fn open(self) -> Self::Output {
        View(&mut self.first)
    }
}
struct Pair<P>(P);
impl<P: Producer> Pair<(P,)> {
    fn from<F: Feed<Output = P, Item = P::Item>>(source: F) -> Self {
        Pair((source.open(),))
    }
    fn and<T: Producer>(self, x: T) -> Pair<(P, T)> {
        Pair((self.0.0, x))
    }
}
impl<P: Producer, Q: Producer> Pair<(P, Q)> {
    fn both<F: FnOnce(P::Item, Q::Item)>(self, f: F) {
        f(self.0.0.take(), self.0.1.take());
    }
}
trait Seed: Sized {
    fn seed() -> Self;
}
impl Seed for u32 {
    fn seed() -> u32 {
        0
    }
}
fn zeros<A: Seed>() -> Array<A> {
    Array { first: A::seed() }
}
fn build<A: Seed + Copy>(value: A) -> Array<A> {
    let mut out = zeros();
    Pair::from(&mut out).and(View(&value)).both(|o, h| *o = *h);
    out
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if build(42u32).first != 42u32 {
        let _ = fail(0);
    }
}
