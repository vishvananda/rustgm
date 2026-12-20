trait Flow: Sized {
    type Item;
    fn get(self) -> Self::Item;
    fn collect<B: Fill<Self::Item>>(self) -> B {
        B::fill(self.get())
    }
    fn map<G, R>(self, g: G) -> Mapped<Self, G>
    where
        G: Fn(Self::Item) -> R,
    {
        Mapped(self, g)
    }
}
struct Mapped<I, G>(I, G);
impl<I: Flow, G, R> Flow for Mapped<I, G>
where
    G: Fn(I::Item) -> R,
{
    type Item = G::Output;
    fn get(self) -> R {
        (self.1)(self.0.get())
    }
}
trait Fill<T>: Sized {
    fn fill(x: T) -> Self;
}
struct Boxed<T>(T);
impl<T> Fill<T> for Boxed<T> {
    fn fill(x: T) -> Self {
        Boxed(x)
    }
}
struct One<'a, T>(&'a mut [T]);
impl<'a, T> Flow for One<'a, T> {
    type Item = &'a mut T;
    fn get(self) -> Self::Item {
        &mut self.0[0]
    }
}
struct Pairs<I>(I);
impl<I: Flow> Flow for Pairs<I> {
    type Item = (usize, I::Item);
    fn get(self) -> Self::Item {
        (0, self.0.get())
    }
}
trait WithIndex: Flow + Sized {
    fn enumerate(self) -> Pairs<Self> {
        Pairs(self)
    }
}
impl<T> WithIndex for One<'_, T> {}
fn check<T, K, F: Fn(&T) -> K>(s: &mut [T], f: F) -> u8 {
    let mut v: Boxed<_> = One(s).enumerate().map(|(i, x)| (f(&*x), i as u8)).collect();
    let k = v.0.1;
    v.0.1 = k + 1;
    v.0.1
}
fn main() {
    let _ = 1 / ((check(&mut [3u16], |x| *x) == 1) as u8);
}
