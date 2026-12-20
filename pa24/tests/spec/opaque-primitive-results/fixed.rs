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
fn tag<I, E>(n: u8) -> impl Parser<I, Output = u8, Error = E> {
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

impl<
    I,
    O,
    P,
    Q,
    E,
    A: Parser<I, Output = O, Error = E>,
    B: Parser<I, Output = P, Error = E>,
    C: Parser<I, Output = Q, Error = E>,
> Parser<I> for (A, B, C)
{
    type Output = (O, P, Q);
    type Error = E;
    fn parse(&mut self, input: I) -> (I, Self::Output, Maybe<Self::Error>) {
        let (i, x, _) = self.0.parse(input);
        let (i, y, _) = self.1.parse(i);
        let (i, z, e) = self.2.parse(i);
        (i, (x, y, z), e)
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

fn cut<I, E, A: Parser<I, Error = E>>(a: A) -> impl Parser<I, Output = A::Output, Error = E> {
    a
}
fn run<I: Copy, E>() -> impl Parser<I, Output = I, Error = E> {
    recognize((
        opt(alt((tag::<I, E>(1), tag::<I, E>(2)))),
        alt((
            map(
                (
                    digit::<I, E>(),
                    opt(pair(tag::<I, E>(1), opt(digit::<I, E>()))),
                ),
                |_| (),
            ),
            map((tag::<I, E>(1), digit::<I, E>()), |_| ()),
        )),
        opt((
            alt((tag::<I, E>(1), tag::<I, E>(2))),
            opt(alt((tag::<I, E>(1), tag::<I, E>(2)))),
            cut(digit::<I, E>()),
        )),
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
