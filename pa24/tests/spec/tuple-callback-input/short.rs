trait Parser<I> {
    type Output;
    type Error;
    fn run(self, input: I) -> (Self::Output, Self::Error);
}
impl<I, F, O, E> Parser<I> for F
where
    F: FnMut(I) -> (O, E),
{
    type Output = O;
    type Error = E;
    fn run(mut self, input: I) -> (O, E) {
        self(input)
    }
}

struct Pair<F, G>(F, G);
impl<I: Copy, F: Parser<I>, G: Parser<I, Error = F::Error>> Parser<I> for Pair<F, G> {
    type Output = (F::Output, G::Output);
    type Error = F::Error;
    fn run(self, input: I) -> (Self::Output, Self::Error) {
        let (a, e) = self.0.run(input);
        let (b, _) = self.1.run(input);
        ((a, b), e)
    }
}
fn separated<I: Copy, A, B, E, F, G, H>(
    first: F,
    sep: G,
    last: H,
) -> impl Parser<I, Output = (A, B), Error = E>
where
    F: Parser<I, Output = A, Error = E>,
    G: Parser<I, Error = E>,
    H: Parser<I, Output = B, Error = E>,
{
    let _ = sep;
    Pair(first, last)
}

struct Map<F, G>(F, G);
impl<I, O, E, F: Parser<I, Error = E>, G: FnMut(<F as Parser<I>>::Output) -> O> Parser<I>
    for Map<F, G>
{
    type Output = O;
    type Error = E;
    fn run(mut self, input: I) -> (O, E) {
        let (v, e) = self.0.run(input);
        ((self.1)(v), e)
    }
}
fn map<I, O, E, F, G>(f: F, g: G) -> impl Parser<I, Output = O, Error = E>
where
    F: Parser<I, Error = E>,
    G: FnMut(<F as Parser<I>>::Output) -> O,
{
    Map(f, g)
}

struct Number(u8);
impl Number {
    fn double(self) -> u8 {
        self.0 * 2
    }
}

fn read<'i>(n: &u8, i: &'i u8) -> (Number, &'i u8) {
    (Number(*n + *i), i)
}
fn sep<'i>(i: &'i u8) -> (u8, &'i u8) {
    (*i, i)
}
fn delimiter<'i>() -> impl Parser<&'i u8, Output = Number, Error = &'i u8> {
    |i| read(&20, i)
}

fn pair<I: Copy, A, B, E, F, G>(first: F, second: G) -> impl Parser<I, Output = (A, B), Error = E>
where
    F: Parser<I, Output = A, Error = E>,
    G: Parser<I, Output = B, Error = E>,
{
    Pair(first, second)
}
fn combine<'i>(s: &u8, i: &'i u8) -> (u8, &'i u8) {
    map(pair(delimiter(), |i| read(s, i)), |(n, _)| n.double()).run(i)
}
fn main() {
    let (v, _) = combine(&20, &1);
    let _ = 1u32 / ((v == 42) as u32);
}
