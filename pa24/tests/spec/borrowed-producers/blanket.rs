trait Storage {
    type Elem;
}
struct Owned<T>(T);
impl<T> Storage for Owned<T> {
    type Elem = T;
}
struct Row<S, A = <S as Storage>::Elem>
where
    S: Storage<Elem = A>,
{
    data: S,
    first: A,
}
type Array<T> = Row<Owned<T>>;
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
impl<P: Producer> Feed for P {
    type Item = P::Item;
    type Output = P;
    fn open(self) -> P {
        self
    }
}
impl<'a, S, A: 'a> Feed for &'a mut Row<S>
where
    S: Storage<Elem = A>,
{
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
    fn and<T: Feed>(self, x: T) -> Pair<(P, T::Output)> {
        Pair((self.0.0, x.open()))
    }
}
impl<P: Producer, Q: Producer> Pair<(P, Q)> {
    fn then<T: Feed>(self, x: T) -> Pair<(P, Q, T::Output)> {
        Pair((self.0.0, self.0.1, x.open()))
    }
}
impl<P: Producer, Q: Producer, R: Producer> Pair<(P, Q, R)> {
    fn visit3<F: FnOnce(P::Item, Q::Item, R::Item)>(self, f: F) {
        f(self.0.0.take(), self.0.1.take(), self.0.2.take());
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
    Row {
        data: Owned(A::seed()),
        first: A::seed(),
    }
}
fn build<A: Seed + Copy>(value: A) -> Array<A> {
    let mut out = zeros();
    Pair::from(&mut out)
        .and(View(&value))
        .then(View(&value))
        .visit3(|o, h, t| {
            *o = *h;
            *o = *t;
        });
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
