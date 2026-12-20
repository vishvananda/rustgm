trait Parser<I> {
    type Output;
    type Error;

    fn parse(&mut self, input: I) -> Self::Output;

    fn flat_map<G, H>(self, next: G) -> Chain<Self, G>
    where
        G: FnMut(Self::Output) -> H,
        H: Parser<I, Error = Self::Error>,
        Self: Sized,
    {
        Chain { first: self, next }
    }
}

struct Chain<F, G> {
    first: F,
    next: G,
}

impl<I: Copy, E, F, G, H> Parser<I> for Chain<F, G>
where
    F: Parser<I, Error = E>,
    G: FnMut(F::Output) -> H,
    H: Parser<I, Error = E>,
{
    type Output = H::Output;
    type Error = E;

    fn parse(&mut self, input: I) -> Self::Output {
        let value = self.first.parse(input);
        (self.next)(value).parse(input)
    }
}

enum Take<E> {
    All,
    Error(E),
}

impl<I, E> Parser<I> for Take<E> {
    type Output = I;
    type Error = E;

    fn parse(&mut self, input: I) -> I {
        input
    }
}

fn take<C, I, E>(_n: C) -> impl Parser<I, Output = I, Error = E> {
    Take::<E>::All
}

fn length<I: Copy, E, F: Parser<I, Error = E>>(f: F) -> impl Parser<I, Output = I, Error = E> {
    f.flat_map(|n| take::<_, I, u16>(n))
}

fn main() {
    let mut parser = length::<u8, (), _>(Take::<()>::All);
    if parser.parse(42) != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
