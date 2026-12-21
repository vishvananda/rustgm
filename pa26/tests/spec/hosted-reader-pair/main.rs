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

struct Both<P, E>(P, Option<E>);
fn both<P, E>(p: P) -> Both<P, E> {
    Both(p, None)
}
impl<I: Copy, T, U, E, A: Read<I, Output = T, Error = E>, B: Read<I, Output = U, Error = E>> Read<I>
    for Both<(A, B), E>
{
    type Output = (T, U);
    type Error = E;
    fn read(&mut self, i: I) -> Result<Self::Output, E> {
        Ok((self.0.0.read(i)?, self.0.1.read(i)?))
    }
}
fn arg<'a, T, F: Fn(&'a str) -> Result<T, &'a str>>(
    f: F,
) -> impl Fn(&'a str) -> Result<T, &'a str> {
    move |i| f(i)
}
fn number<T: std::str::FromStr>(s: &str) -> Result<T, &str> {
    s.parse().map_err(|_| s)
}
fn text(s: &str) -> Result<usize, &str> {
    Ok(s.len())
}
fn run(s: &str) -> Result<(u32, usize), &str> {
    let (n, len) = both((arg(number), arg(text))).read(s)?;
    Ok((n, len))
}
#[cfg(wrong)]
fn mismatch(s: &str) -> Result<(u32, usize), &str> {
    both((arg(number::<u64>), arg(text))).read(s)
}
fn main() {
    println!("{:?}", run("123"));
}
