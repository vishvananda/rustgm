use std::marker::PhantomData;
trait Stream {
    fn advance(&mut self);
}
trait Fault<I> {}
trait Parser<I, O, E> {
    fn next(&mut self, i: &mut I) -> Result<O, E>;
    fn value<V: Copy>(self, v: V) -> Value<Self, I, O, V, E>
    where
        Self: Sized,
    {
        Value(self, v, PhantomData)
    }
}
struct Value<P, I, O, V, E>(P, V, PhantomData<(I, O, E)>);
impl<P: Parser<I, O, E>, I, O, V: Copy, E> Parser<I, V, E> for Value<P, I, O, V, E> {
    fn next(&mut self, i: &mut I) -> Result<V, E> {
        self.0.next(i)?;
        Ok(self.1)
    }
}
impl<I: Stream, O, E, F> Parser<I, O, E> for F
where
    F: FnMut(&mut I) -> Result<O, E>,
{
    fn next(&mut self, i: &mut I) -> Result<O, E> {
        self(i)
    }
}
impl<I: Stream, O, U, E, A: Parser<I, O, E>, B: Parser<I, U, E>> Parser<I, (O, U), E> for (A, B) {
    fn next(&mut self, i: &mut I) -> Result<(O, U), E> {
        Ok((self.0.next(i)?, self.1.next(i)?))
    }
}
fn trace<I: Stream, O, E: Fault<I>>(parser: impl Parser<I, O, E>) -> impl Parser<I, O, E> {
    parser
}
fn opt<I: Stream, O, E: Fault<I>, P: Parser<I, O, E>>(
    mut parser: P,
) -> impl Parser<I, Option<O>, E> {
    trace(move |i: &mut I| parser.next(i).map(Some))
}
fn empty<I: Stream, E: Fault<I>>(input: &mut I) -> Result<(), E> {
    input.advance();
    Ok(())
}
#[cfg(residual)]
fn fail<I: Stream, O, E: Fault<I>>(_: &mut I) -> Result<O, E> {
    panic!()
}
fn run<I: Stream, E: Fault<I>>(input: &mut I) -> Result<u8, E> {
    trace(move |i: &mut I| {
        #[cfg(not(residual))]
        let sign = opt(trace(move |j: &mut _| empty.value(true).next(j)));
        #[cfg(residual)]
        let sign = opt(trace(move |j: &mut _| {
            let positive = empty.value(true).next(j)?;
            match positive {
                true => empty.value(true).next(j),
                false => fail.next(j),
            }
        }));
        (sign, empty).value(42).next(i)
    })
    .next(input)
}
impl Stream for u8 {
    fn advance(&mut self) {
        *self += 1;
    }
}
impl Fault<u8> for () {}
fn main() {
    let mut cursor = 0;
    assert_eq!(run::<_, ()>(&mut cursor), Ok(42));
    #[cfg(not(residual))]
    assert_eq!(cursor, 2);
    #[cfg(residual)]
    assert_eq!(cursor, 3);
}
