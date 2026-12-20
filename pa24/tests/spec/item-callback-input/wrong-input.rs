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
fn read(i: &u8) -> (&u8, Mark<&u8>) {
    (i, Mark::Seen(i))
}
fn empty<I, E>() -> impl Fn(I) -> (I, Mark<E>) {
    |i| (i, Mark::Empty)
}
fn relay<I, F: Parser<I>>(f: F) -> impl Parser<I, Output = F::Output, Error = F::Error> {
    f
}
fn drive<I, O, E, F>(f: F) -> impl Parser<I, Output = O, Error = E>
where
    F: Parser<I, Output = O, Error = E>,
{
    f
}
fn parse(i: &u8) -> (&u8, Mark<&u8>) {
    drive(relay(alt((read, empty::<&u16, &u16>())))).run(i)
}
fn main() {
    let (v, m) = parse(&42);
    let n = match m {
        Mark::Seen(_) => 0,
        Mark::Empty => 42,
    };
    let _ = 1u32 / ((*v == 42 && n == 42) as u32);
}
