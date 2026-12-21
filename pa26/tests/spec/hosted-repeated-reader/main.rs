struct Mark<I>(I);
trait Read<I> {
    type Output;
    type Error;
    fn read(&mut self, input: I) -> Result<(I, Self::Output), Self::Error>;
}
impl<I, T, E, F: FnMut(I) -> Result<(I, T), E>> Read<I> for F {
    type Output = T;
    type Error = E;
    fn read(&mut self, input: I) -> Result<(I, T), E> {
        self(input)
    }
}
fn repeat<I, P: Read<I>>(mut p: P) -> impl Read<I, Output = Vec<P::Output>, Error = P::Error> {
    move |i: I| -> Result<(I, Vec<P::Output>), P::Error> {
        let (input, v) = p.read(i)?;
        Ok((input, vec![v]))
    }
}
fn size(input: &str) -> Result<(&str, usize), Mark<&str>> {
    if input.is_empty() {
        Err(Mark(input))
    } else {
        Ok((input, input.len()))
    }
}
fn list(input: &str) -> Result<(&str, Vec<usize>), Mark<&str>> {
    repeat(size).read(input)
}
#[cfg(escape)]
fn escaped(input: &str) -> Result<(&str, Vec<usize>), Mark<&'static str>> {
    repeat(size).read(input)
}
fn main() {
    let (s, v) = list("xyz").unwrap_or_default();
    println!("{s} {v:?} {}", list("").is_err());
}
