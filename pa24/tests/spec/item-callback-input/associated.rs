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

enum Mark<T> {
    Seen(T),
    Empty,
}
fn generic<I, E>(i: I) -> (I, Mark<E>) {
    (i, Mark::Empty)
}
trait Decode {
    fn decode(x: &u8) -> Self;
}
impl Decode for u8 {
    fn decode(x: &u8) -> Self {
        *x
    }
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

fn parse(i: &u8) -> (u8, Mark<&u8>) {
    map(generic, Decode::decode).run(i)
}
fn main() {
    let (v, _) = parse(&42);
    let _ = 1u32 / ((v == 42) as u32);
}
