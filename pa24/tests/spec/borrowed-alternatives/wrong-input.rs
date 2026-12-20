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

fn read<'i>(n: &u8, i: &'i u8) -> (u8, &'i u8) {
    (*n + *i, i)
}
fn sep<'i>(i: &'i u8) -> (u8, &'i u8) {
    (*i, i)
}

struct Choice<L>(L);
fn alt<L>(v: L) -> Choice<L> {
    Choice(v)
}
impl<I, O, E, A, B> Parser<I> for Choice<(A, B)>
where
    A: Parser<I, Output = O, Error = E>,
    B: Parser<I, Output = O, Error = E>,
{
    type Output = O;
    type Error = E;
    fn run(self, input: I) -> (O, E) {
        self.0.0.run(input)
    }
}
fn spaced<I, O, E, F, G, H>(_a: F, b: G, _c: H) -> impl Parser<I, Output = O, Error = E>
where
    F: Parser<I, Error = E>,
    G: Parser<I, Output = O, Error = E>,
    H: Parser<I, Error = E>,
{
    b
}
fn combine<'i>(s: &u8, i: &'i u8) -> (u8, &'i u8) {
    spaced(
        sep,
        alt((
            map(
                separated(|i: &u16| read(s, i), sep, |i| read(s, i)),
                |(a, b)| a + b,
            ),
            map(separated(|i| read(s, i), sep, |i| read(s, i)), |(a, b)| {
                a + b
            }),
        )),
        sep,
    )
    .run(i)
}
fn main() {
    let s = 20u8;
    let (t, _) = combine(&s, &1u8);
    let _ = 1u32 / ((t == 42) as u32);
}
