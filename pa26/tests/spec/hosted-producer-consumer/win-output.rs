trait Flow: Sized {
    type Item;
    fn get(self) -> Self::Item;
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
trait Callback<X> {
    type Output;
    fn call(self, x: X) -> Self::Output;
}
trait Indexed: Flow {
    fn drive<C: Callback<Self::Item>>(self, callback: C) -> C::Output;
}
impl<I: Indexed, G, R> Indexed for Mapped<I, G>
where
    G: Fn(I::Item) -> R,
{
    fn drive<C: Callback<Self::Item>>(self, callback: C) -> C::Output {
        callback.call(self.get())
    }
}
struct Windows<'a, T>(&'a [T]);
impl<'a, T> Windows<'a, T> {
    fn new(_: usize, s: &'a [T]) -> Self {
        Windows(s)
    }
}
impl<'a, T> Flow for Windows<'a, T> {
    type Item = &'a [T];
    fn get(self) -> Self::Item {
        self.0
    }
}
impl<T> Indexed for Windows<'_, T> {
    fn drive<C: Callback<Self::Item>>(self, callback: C) -> C::Output {
        callback.call(self.get())
    }
}
struct Arrays<'a, T, const N: usize>(&'a [T]);
impl<'a, T, const N: usize> Flow for Arrays<'a, T, N> {
    type Item = &'a [T; N];
    fn get(self) -> Self::Item {
        self.0.try_into().unwrap()
    }
}
impl<T, const N: usize> Indexed for Arrays<'_, T, N> {
    fn drive<C: Callback<Self::Item>>(self, callback: C) -> C::Output {
        Windows::new(N, self.0)
            .map(|slice| slice.try_into().unwrap())
            .drive(callback)
    }
}
struct Total;
impl Callback<&[u8; 2]> for Total {
    type Output = u8;
    fn call(self, x: &[u8; 2]) -> u8 {
        x[0] + x[1]
    }
}
fn main() {
    let value = Arrays::<u8, 2>(&[3u8, 4]).drive(Total);
    assert_eq!(value, 7u8);
}
