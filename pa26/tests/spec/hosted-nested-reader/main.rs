trait Read<I> {
    type Output;
    type Error;
    fn read(&mut self, input: I) -> Result<Self::Output, Self::Error>;
}
impl<I, T, E, F> Read<I> for F
where
    F: FnMut(I) -> Result<T, E>,
{
    type Output = T;
    type Error = E;
    fn read(&mut self, input: I) -> Result<T, E> {
        self(input)
    }
}
fn token<I, E>(_: &str) -> impl Fn(I) -> Result<I, E> {
    |i| Ok(i)
}
fn map<I, T, E, P: Read<I, Error = E>, F: FnMut(P::Output) -> T>(
    mut p: P,
    mut f: F,
) -> impl Read<I, Output = T, Error = E> {
    move |i| Ok(f(p.read(i)?))
}
struct Choice<X>(X);
impl<I, T, E, A: Read<I, Output = T, Error = E>, B: Read<I, Output = T, Error = E>> Read<I>
    for Choice<(A, B)>
{
    type Output = T;
    type Error = E;
    fn read(&mut self, input: I) -> Result<T, E> {
        self.0.0.read(input)
    }
}
fn choice<X>(x: X) -> Choice<X> {
    Choice(x)
}
fn between<
    I,
    T,
    E,
    A: Read<I, Error = E>,
    P: Read<I, Output = T, Error = E>,
    B: Read<I, Error = E>,
>(
    _a: A,
    p: P,
    _b: B,
) -> impl Read<I, Output = T, Error = E> {
    p
}
fn words(_: &str) -> Result<Vec<u32>, &str> {
    Ok(vec![1, 2])
}
fn list(input: &str) -> Result<Vec<u32>, &str> {
    map(
        choice((
            between(token("["), words, token("]")),
            between(token("("), words, token(")")),
        )),
        |x| x,
    )
    .read(input)
}
fn count(input: &str) -> Result<usize, &str> {
    map(between(token("["), words, token("]")), |x| x.len()).read(input)
}
#[cfg(escape)]
fn escape(s: &str) -> Result<Vec<u32>, &'static str> {
    list(s)
}
fn main() {
    println!("{:?} {:?}", list("x"), count("x"));
}
