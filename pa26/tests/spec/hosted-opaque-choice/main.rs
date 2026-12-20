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
fn tag<I, E>(n: u8) -> impl Fn(I) -> Result<(I, u8), E> {
    move |input| Ok((input, n))
}
fn value<I, A: Copy, E, F: Parser<I, Error = E>>(
    val: A,
    mut parser: F,
) -> impl Parser<I, Output = A, Error = E> {
    move |i: I| {
        let (i, _) = parser.parse(i)?;
        Ok((i, val))
    }
}
struct Choice<A, B>(A, B);
impl<I, A: Parser<I>, B: Parser<I, Output = A::Output, Error = A::Error>> Parser<I>
    for Choice<A, B>
{
    type Output = A::Output;
    type Error = A::Error;
    fn parse(&mut self, input: I) -> Result<(I, Self::Output), Self::Error> {
        self.0.parse(input)
    }
}
fn run<I, E>(input: I) -> Result<(I, bool), E> {
    let (i, opt) = opt(Choice(value(false, tag(1)), value(true, tag(2)))).parse(input)?;
    let sign = opt.unwrap_or(true);
    Ok((i, sign))
}
fn main() {
    let (i, sign) = run::<u8, ()>(42).unwrap();
    println!("{}", i + sign as u8);
}
