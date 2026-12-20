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
fn wrap<'a, T, P: Read<&'a str, Output = T, Error = &'a str>>(
    p: P,
) -> impl Read<&'a str, Output = T, Error = &'a str> {
    p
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
fn list(input: &str) -> Result<u32, &str> {
    wrap(choice((
        map(token("a"), |_| 1u32),
        map(token("b"), |_| 2u32),
    )))
    .read(input)
}
#[cfg(wrong)]
fn different(input: &str) -> Result<u32, &str> {
    wrap(choice((
        map(token("a"), |_| 1u32),
        map(token("b"), |_| true),
    )))
    .read(input)
}
fn main() {
    println!("{:?}", list("abc"));
}
