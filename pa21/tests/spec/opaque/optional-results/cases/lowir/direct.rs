enum Maybe<T> {
    Empty,
    Item(T),
}
impl<T> Maybe<T> {
    fn unwrap_or(self, fallback: T) -> T {
        match self {
            Maybe::Item(t) => t,
            Maybe::Empty => fallback,
        }
    }
}
trait Parser<I> {
    type Output;
    type Error;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>);
}
struct Optional<F>(F);
impl<I, F: Parser<I>> Parser<I> for Optional<F> {
    type Output = Maybe<F::Output>;
    type Error = F::Error;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>) {
        let (i, out, err) = self.0.parse(input);
        (i, Maybe::Item(out), err)
    }
}
fn opt<I, E, F: Parser<I, Error = E>>(
    f: F,
) -> impl Parser<I, Output = Maybe<F::Output>, Error = E> {
    Optional(f)
}
struct Mark<A, E>(A, Maybe<E>);
impl<I, A: Copy, E> Parser<I> for Mark<A, E> {
    type Output = A;
    type Error = E;
    fn parse(&mut self, input: I) -> (I, A, Maybe<Self::Error>) {
        (input, self.0, Maybe::Empty)
    }
}
fn value<I, A: Copy, E>(val: A) -> impl Parser<I, Output = A, Error = E> {
    Mark(val, Maybe::<E>::Empty)
}
fn run<I, E>(input: I) -> (I, bool, Maybe<E>) {
    let (i, opt, err) = opt(Mark(false, Maybe::<E>::Empty)).parse(input);
    let sign = opt.unwrap_or(true);
    (i, sign, err)
}
fn main() {
    let (i, sign, _) = run::<u8, ()>(42);
    if i != 42 || sign {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
