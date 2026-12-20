use std::marker::PhantomData;

trait Stream {
    type Slice;
    fn take(&mut self, prefix: &str) -> Self::Slice;
}
impl<'i> Stream for &'i str {
    type Slice = &'i str;
    fn take(&mut self, prefix: &str) -> Self::Slice {
        let (v, r) = self.split_at(prefix.len());
        *self = r;
        v
    }
}
trait Parser<I, O, E>: Sized {
    fn parse_next(&mut self, input: &mut I) -> Result<O, E>;
    fn void(self) -> Void<Self, I, O, E> {
        Void(self, PhantomData)
    }
}

struct Void<F, I, O, E>(F, PhantomData<(I, O, E)>);
impl<F, I, O, E> Parser<I, (), E> for Void<F, I, O, E>
where
    F: Parser<I, O, E>,
{
    fn parse_next(&mut self, input: &mut I) -> Result<(), E> {
        self.0.parse_next(input)?;
        Ok(())
    }
}
impl<'a, I: Stream, E> Parser<I, I::Slice, E> for &'a str {
    fn parse_next(&mut self, input: &mut I) -> Result<I::Slice, E> {
        Ok(input.take(self))
    }
}
impl<I, O, E, F> Parser<I, O, E> for F
where
    F: FnMut(&mut I) -> Result<O, E>,
{
    fn parse_next(&mut self, i: &mut I) -> Result<O, E> {
        self(i)
    }
}
#[cfg(wrong)]
type Output = u8;
#[cfg(not(wrong))]
type Output = ();

fn phrase<'a>(word: &'static str) -> impl Parser<&'a str, Output, ()> {
    word.void()
}
fn main() {
    let data = String::from("no!");
    let mut input = data.as_str();
    phrase("no").parse_next(&mut input).unwrap();
    assert_eq!(input, "!");
}
