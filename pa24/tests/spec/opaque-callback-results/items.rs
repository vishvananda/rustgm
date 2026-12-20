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
impl<I, O, E, F: FnMut(I) -> (I, O, Maybe<E>)> Parser<I> for F {
    type Output = O;
    type Error = E;
    fn parse(&mut self, input: I) -> (I, O, Maybe<E>) {
        self(input)
    }
}
fn tag<I, E>(n: u8) -> impl Fn(I) -> (I, u8, Maybe<E>) {
    move |i| (i, n, Maybe::Empty)
}
struct Choice<L>(L);
fn alt<L>(list: L) -> Choice<L> {
    Choice(list)
}
impl<I, O, E, A: Parser<I, Output = O, Error = E>, B: Parser<I, Output = O, Error = E>> Parser<I>
    for Choice<(A, B)>
{
    type Output = O;
    type Error = E;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>) {
        self.0.0.parse(input)
    }
}

fn digit<I: Copy, E>(input: I) -> (I, I, Maybe<E>) {
    (input, input, Maybe::Empty)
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
fn run<I: Copy, E>(input: I) -> (I, (), Maybe<E>) {
    map((digit, digit), |_| ()).parse(input)
}
fn main() {
    let (i, _, _) = run::<u8, ()>(42);
    if i != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
