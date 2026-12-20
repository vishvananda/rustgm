trait Parser<I> {
    type Output;
    type Error;

    fn parse(&mut self, input: I) -> Self::Output;

    fn and<G, O>(self, rhs: G) -> Pair<Self, G>
    where
        G: Parser<I, Output = O, Error = Self::Error>,
        Self: Sized,
    {
        Pair(self, rhs)
    }
}

struct Pair<F, G>(F, G);

impl<I: Copy, E, F: Parser<I, Error = E>, G: Parser<I, Error = E>> Parser<I> for Pair<F, G> {
    type Output = (F::Output, G::Output);
    type Error = E;

    fn parse(&mut self, input: I) -> Self::Output {
        (self.0.parse(input), self.1.parse(input))
    }
}

struct Skip<F, G>(F, G);

impl<I: Copy, E, F: Parser<I, Error = E>, G: Parser<I, Error = E>> Parser<I> for Skip<F, G> {
    type Output = G::Output;
    type Error = E;

    fn parse(&mut self, input: I) -> Self::Output {
        let _ = self.0.parse(input);
        self.1.parse(input)
    }
}

fn after<I: Copy, O, E, F, G>(first: F, second: G) -> impl Parser<I, Output = O, Error = E>
where
    F: Parser<I, Error = E>,
    G: Parser<I, Output = O, Error = E>,
{
    Skip(first, second)
}

fn pair<I: Copy, A, B, E, F, G, H>(
    first: F,
    sep: G,
    second: H,
) -> impl Parser<I, Output = (A, B), Error = E>
where
    F: Parser<I, Output = A, Error = E>,
    G: Parser<I, Error = E>,
    H: Parser<I, Output = B, Error = E>,
{
    first.and(after(sep, second))
}

impl<I, F, O> Parser<I> for F
where
    F: FnMut(I) -> O,
{
    type Output = O;
    type Error = ();
    fn parse(&mut self, input: I) -> O {
        self(input)
    }
}

struct Echo;

impl Parser<u8> for Echo {
    type Output = u8;
    type Error = ();

    fn parse(&mut self, input: u8) -> u8 {
        input
    }
}

fn main() {
    let mut parser = pair(Echo, Echo, Echo);
    let (x, y) = parser.parse(21);
    println!("{}", x + y);
}
