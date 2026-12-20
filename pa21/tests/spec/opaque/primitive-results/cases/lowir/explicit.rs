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

struct Token<O, E>(O, Maybe<E>);
impl<I, O: Copy, E> Parser<I> for Token<O, E> {
    type Output = O;
    type Error = E;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>) {
        (input, self.0, Maybe::Empty)
    }
}
fn byte<I, E>(n: u8) -> impl Parser<I, Output = u8, Error = E> {
    Token(n, Maybe::<E>::Empty)
}
struct Start<F>(F);
impl<I: Copy, F: Parser<I>> Parser<I> for Start<F> {
    type Output = I;
    type Error = F::Error;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>) {
        let (i, _, e) = self.0.parse(input);
        (i, input, e)
    }
}
fn start<I: Copy, E, A: Parser<I, Error = E>>(a: A) -> impl Parser<I, Output = I, Error = E> {
    Start(a)
}
impl<I, O, P, E, A: Parser<I, Output = O, Error = E>, B: Parser<I, Output = P, Error = E>> Parser<I>
    for (A, B)
{
    type Output = (O, P);
    type Error = E;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>) {
        let (i, x, _) = self.0.parse(input);
        let (i, y, e) = self.1.parse(i);
        (i, (x, y), e)
    }
}
fn pair<I, O, P, E, A: Parser<I, Output = O, Error = E>, B: Parser<I, Output = P, Error = E>>(
    a: A,
    b: B,
) -> impl Parser<I, Output = (O, P), Error = E> {
    (a, b)
}
fn run<I: Copy, E>() -> impl Parser<I, Output = I, Error = E> {
    start((
        byte::<I, E>(1),
        opt(pair(byte::<I, E>(1), opt(byte::<I, E>(2)))),
    ))
}
fn main() {
    let (i, j, _) = run::<u8, ()>().parse(42);
    if i != 42 || j != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
