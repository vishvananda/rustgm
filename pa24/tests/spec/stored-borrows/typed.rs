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
    fn visit<F: FnOnce(P::Item)>(self, f: F) {
        f(self.0.0.take());
    }
}
enum Maybe<T> {
    Empty,
    Some(T),
}
fn zeros<A>() -> Array<Maybe<A>> {
    Array {
        first: Maybe::Empty,
    }
}
fn build<'a, A: Copy + 'static>(value: &'a A) -> Array<Maybe<&'a A>> {
    let mut out: Array<Maybe<&'a A>> = zeros();
    Pair::from(&mut out).visit(|o| *o = Maybe::Some(value));
    out
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let value = 42u32;
    let item = build(&value);
    let n = match item.first {
        Maybe::Empty => 0u32,
        Maybe::Some(v) => *v,
    };
    if n != 42u32 {
        let _ = fail(0);
    }
}
