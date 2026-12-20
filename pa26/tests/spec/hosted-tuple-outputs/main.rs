trait Parser<I> {
    type Output;
    type Error;
    fn parse(&mut self, input: I) -> Result<(I, Self::Output), Self::Error>;
}
struct Optional<F>(F);
impl<I, F: Parser<I>> Parser<I> for Optional<F> {
    type Output = Option<F::Output>;
    type Error = F::Error;
    fn parse(&mut self, input: I) -> Result<(I, Self::Output), Self::Error> {
        let (i, out) = self.0.parse(input)?;
        Ok((i, Some(out)))
    }
}
fn opt<I, E, F: Parser<I, Error = E>>(
    f: F,
) -> impl Parser<I, Output = Option<F::Output>, Error = E> {
    Optional(f)
}
impl<I, O, E, F: FnMut(I) -> Result<(I, O), E>> Parser<I> for F {
    type Output = O;
    type Error = E;
    fn parse(&mut self, input: I) -> Result<(I, O), E> {
        self(input)
    }
}
fn tag<I, E>(n: u8) -> impl FnMut(I) -> Result<(I, u8), E> {
    move |input| Ok((input, n))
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
    fn parse(&mut self, input: I) -> Result<(I, Self::Output), Self::Error> {
        self.0.0.parse(input)
    }
}
fn digit<I: Copy, E>(input: I) -> Result<(I, I), E> {
    Ok((input, input))
}
impl<I, O, P, E, A: Parser<I, Output = O, Error = E>, B: Parser<I, Output = P, Error = E>> Parser<I>
    for (A, B)
{
    type Output = (O, P);
    type Error = E;
    fn parse(&mut self, input: I) -> Result<(I, Self::Output), Self::Error> {
        let (i, x) = self.0.parse(input)?;
        let (i, y) = self.1.parse(i)?;
        Ok((i, (x, y)))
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
        let (i, x) = a.parse(i)?;
        Ok((i, b(x)))
    }
}
fn recognize<I: Copy, E, A: Parser<I, Error = E>>(
    mut a: A,
) -> impl Parser<I, Output = I, Error = E> {
    move |i: I| {
        let (i, _) = a.parse(i)?;
        Ok((i, i))
    }
}
fn run<I: Copy, E>(input: I) -> Result<(I, I), E> {
    recognize((
        opt(alt((tag(1), tag(2)))),
        alt((
            map((digit, opt(pair(tag(1), opt(digit)))), |_| ()),
            map((tag(1), digit), |_| ()),
        )),
    ))
    .parse(input)
}
fn main() {
    let (i, v) = run::<u8, ()>(42).unwrap();
    assert_eq!(i, v);
    println!("{}", i);
}
