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
    type Error: Problem<I>;
    fn map<F, O>(self, op: F) -> Mapper<Self, F>
    where
        F: FnMut(Self::Output) -> O,
        Self: Sized,
    {
        Mapper(self, op)
    }

    fn read(self, input: I) -> (Self::Output, Maybe<Self::Error>);
}
struct Number<T, E>(T, Maybe<E>);
impl<I: Source<Item = u8>, T: Build, E: Problem<I>> Parser<I> for Number<T, E> {
    type Output = T;
    type Error = E;
    fn read(self, _: I) -> (Self::Output, Maybe<Self::Error>) {
        (self.0, self.1)
    }
}
fn supplied<I: Source<Item = u8>, T: Build, E: Problem<I>>(
    n: u8,
) -> impl Parser<I, Output = T, Error = E> {
    Number::<T, E>(T::build(n), Maybe::Empty)
}
fn forwarded<I: Source<Item = u8>, E: Problem<I>>() -> impl Parser<I, Output = u8, Error = E> {
    supplied::<I, u8, E>(42)
}

struct Mapper<A, F>(A, F);
impl<I, O, E: Problem<I>, A: Parser<I, Error = E>, F: FnMut(<A as Parser<I>>::Output) -> O>
    Parser<I> for Mapper<A, F>
{
    type Output = O;
    type Error = E;
    fn read(mut self, input: I) -> (Self::Output, Maybe<Self::Error>) {
        let (t, e) = self.0.read(input);
        ((self.1)(t), e)
    }
}
fn cast(n: u8) -> i8 {
    n as i8
}
fn converted<I: Source<Item = u8>, E: Problem<I>>() -> impl Parser<I, Output = i8, Error = E> {
    forwarded().map(cast)
}
fn main() {
    let (v, _) = converted::<u16, ()>().read(1);
    if v != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}

impl<I, O, E: Problem<I>, F: FnMut(I) -> (O, Maybe<E>)> Parser<I> for F {
    type Output = O;
    type Error = E;
    fn read(mut self, input: I) -> (O, Maybe<E>) {
        self(input)
    }
}
