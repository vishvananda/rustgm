enum Maybe<T> {
    Empty,
    Item(T),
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
impl<I, O, E, F: FnMut(I) -> (I, O, Maybe<E>)> Parser<I> for F {
    type Output = O;
    type Error = E;
    fn parse(&mut self, input: I) -> (I, O, Maybe<E>) {
        self(input)
    }
}
fn tag<I, E>(n: u8) -> impl Parser<I, Output = u8, Error = E> {
    move |i| (i, n, Maybe::Empty)
}
fn digit<I: Copy, E>() -> impl Parser<I, Output = I, Error = E> {
    |i: I| (i, i, Maybe::Empty)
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
fn map<I, O, E, A: Parser<I, Error = E>, B: FnMut(A::Output) -> O>(
    mut a: A,
    mut b: B,
) -> impl Parser<I, Output = O, Error = E> {
    move |i: I| {
        let (i, x, e) = a.parse(i);
        (i, b(x), e)
    }
}

fn recognize<I: Copy, E, A: Parser<I, Error = E>>(
    mut a: A,
) -> impl Parser<I, Output = I, Error = E> {
    move |i: I| {
        let (i, _, e) = a.parse(i);
        (i, i, e)
    }
}
fn run<I: Copy, E>() -> impl Parser<I, Output = I, Error = E> {
    recognize(map(
        (digit(), opt(pair(tag(1), opt(digit())))),
        |_: (I, Maybe<(u16, Maybe<I>)>)| (),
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
