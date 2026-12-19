trait Stream {
    type Slice;
    fn finish(&mut self) -> Self::Slice;
}
trait Failure<I: Stream>: Sized {
    type Inner;
    fn into_inner(self) -> Result<Self::Inner, Self>;
}
struct Ref<'a, P, I, O, E>(&'a mut P, std::marker::PhantomData<(I, O, E)>);
trait Parse<I, O, E> {
    fn next(&mut self, input: &mut I) -> Result<O, E>;
    fn by_ref(&mut self) -> Ref<'_, Self, I, O, E>
    where
        Self: Sized,
    {
        Ref(self, std::marker::PhantomData)
    }
    fn parse(&mut self, mut input: I) -> Result<O, E::Inner>
    where
        Self: Sized,
        I: Stream,
        E: Failure<I>,
        E::Inner: Failure<I>,
    {
        let (value, _) = (self.by_ref(), end)
            .next(&mut input)
            .map_err(|e| e.into_inner().unwrap_or_else(|_| panic!()))?;
        Ok(value)
    }
}
impl<P, I, O, E> Parse<I, O, E> for Ref<'_, P, I, O, E>
where
    P: Parse<I, O, E>,
{
    fn next(&mut self, i: &mut I) -> Result<O, E> {
        self.0.next(i)
    }
}
impl<F, I: Stream, O, E> Parse<I, O, E> for F
where
    F: FnMut(&mut I) -> Result<O, E>,
{
    fn next(&mut self, i: &mut I) -> Result<O, E> {
        self(i)
    }
}
impl<P, Q, I: Stream, A, B, E: Failure<I>> Parse<I, (A, B), E> for (P, Q)
where
    P: Parse<I, A, E>,
    Q: Parse<I, B, E>,
{
    fn next(&mut self, i: &mut I) -> Result<(A, B), E> {
        Ok((self.0.next(i)?, self.1.next(i)?))
    }
}
// Both halves of the pair must use the same error type.
#[cfg(wrong_error)]
fn end<I: Stream>(i: &mut I) -> Result<I::Slice, ()> {
    Ok(i.finish())
}
#[cfg(not(wrong_error))]
fn end<I: Stream, E: Failure<I>>(i: &mut I) -> Result<I::Slice, E> {
    Ok(i.finish())
}
impl Stream for u8 {
    type Slice = ();
    fn finish(&mut self) {}
}
struct Problem(u8);
impl Failure<u8> for Problem {
    type Inner = Problem;
    fn into_inner(self) -> Result<Self, Self> {
        Ok(self)
    }
}
fn read(i: &mut u8) -> Result<u8, Problem> {
    if *i == 0 { Err(Problem(7)) } else { Ok(*i + 1) }
}
fn main() {
    let mut reader: fn(&mut u8) -> Result<u8, Problem> = read;
    let value = Parse::<u8, u8, Problem>::parse(&mut reader, 41);
    assert!(matches!(value, Ok(42)));
    let failure = Parse::<u8, u8, Problem>::parse(&mut reader, 0);
    assert!(matches!(failure, Err(Problem(7))));
}
