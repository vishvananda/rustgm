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

enum Mark<T> {
    Seen(T),
    Empty,
}
fn empty<I, E>() -> impl Fn(I) -> (I, Mark<E>) {
    |i| (i, Mark::Empty)
}
fn generic<I, E>(i: I) -> (I, Mark<E>) {
    (i, Mark::Empty)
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

fn byte(v: &u8) -> u8 {
    *v
}
fn parse(i: &u8) -> (u8, Mark<&u8>) {
    map(alt((generic, empty::<_, u8>())), |v| byte(v)).run(i)
}
fn main() {
    let (v, m) = parse(&42);
    let n = match m {
        Mark::Seen(_) => 0,
        Mark::Empty => 42,
    };
    let _ = 1u32 / ((v == 42 && n == 42) as u32);
}
