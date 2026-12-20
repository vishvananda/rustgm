enum Maybe<T> {
    Empty,
    Item(T),
}
trait Build {
    fn build(n: u8) -> Self;
}
impl Build for u8 {
    fn build(n: u8) -> Self {
        n
    }
}
trait Source {
    type Item;
}
impl Source for u16 {
    type Item = u8;
}
trait Problem<I> {}
impl Problem<u16> for () {}
trait Parser<I> {
    type Output;
    type Error;
    fn read(self, input: I) -> (Self::Output, Maybe<Self::Error>);
}
struct Number<T, E>(T, Maybe<E>);
impl<I: Source<Item = u8>, T: Build, E: Problem<I>> Parser<I> for Number<T, E> {
    type Output = Maybe<T>;
    type Error = E;
    fn read(self, _: I) -> (Self::Output, Maybe<Self::Error>) {
        (Maybe::Item(self.0), self.1)
    }
}
fn supplied<I: Source<Item = u8>, T: Build, E: Problem<I>>(
    n: u8,
) -> impl Parser<I, Output = Maybe<T>, Error = E> {
    Number::<T, E>(T::build(n), Maybe::Empty)
}
fn forwarded<I: Source<Item = u8>, E: Problem<I>>() -> impl Parser<I, Output = Maybe<u8>, Error = E>
{
    supplied(42)
}
fn main() {
    let (v, _) = forwarded::<u16, ()>().read(1);
    if (match v {
        Maybe::Item(t) => t != 42,
        Maybe::Empty => true,
    }) {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
