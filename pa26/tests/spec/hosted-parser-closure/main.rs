trait Stream {
    type Slice;
    fn peek(&self) -> bool;
    fn finish(&mut self) -> Self::Slice;
}
trait Fault<I> {}
trait Parser<I, O, E> {
    fn next(&mut self, i: &mut I) -> Result<O, E>;
}
impl<I: Stream, O, E, F> Parser<I, O, E> for F
where
    F: FnMut(&mut I) -> Result<O, E>,
{
    fn next(&mut self, i: &mut I) -> Result<O, E> {
        self(i)
    }
}
fn trace<I: Stream, O, E: Fault<I>>(parser: impl Parser<I, O, E>) -> impl Parser<I, O, E> {
    parser
}
fn finish<I: Stream, E: Fault<I>, const FAST: bool>(input: &mut I) -> Result<I::Slice, E> {
    if FAST != input.peek() {
        panic!("wrong branch");
    }
    Ok(input.finish())
}
#[cfg(not(wrong_error))]
fn run<I: Stream, E: Fault<I>>(input: &mut I) -> Result<I::Slice, E> {
    trace(move |i: &mut I| {
        if i.peek() {
            finish::<_, _, true>(i)
        } else {
            finish::<_, _, false>(i)
        }
    })
    .next(input)
}
#[cfg(wrong_error)]
fn run<I: Stream, E: Fault<I>>(input: &mut I) -> Result<I::Slice, E> {
    trace(move |i: &mut I| Err::<I::Slice, _>(false)).next(input)
}
impl Stream for u8 {
    type Slice = u16;
    fn peek(&self) -> bool {
        *self > 0
    }
    fn finish(&mut self) -> u16 {
        *self as u16 + 1
    }
}
impl Fault<u8> for () {}
impl<I> Fault<I> for bool {}
fn main() {
    assert_eq!(run::<_, ()>(&mut 41u8), Ok(42));
    assert_eq!(run::<_, ()>(&mut 0u8), Ok(1));
}
