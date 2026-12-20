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
fn read(i: &u8) -> (&u8, Mark<&u8>) {
    (i, Mark::Seen(i))
}
fn empty<I, E>() -> impl Fn(I) -> (I, Mark<E>) {
    |i| (i, Mark::Empty)
}
fn narrow<'i, O, P>(p: P) -> impl Parser<&'i u8, Output = O, Error = Mark<&'i u8>>
where
    P: Parser<&'i u8, Output = O, Error = Mark<&'i u8>>,
{
    p
}
fn maker<'i>() -> impl Parser<&'i u8, Output = &'i u8, Error = Mark<&'i u8>> {
    {
        let p = empty();
        narrow(p)
    }
}
fn main() {
    let (v, mark) = maker().run(&42);
    let valid = match mark {
        Mark::Seen(b) => *b == 42,
        Mark::Empty => true,
    };
    let _ = 1u32 / ((*v == 42 && valid) as u32);
}
