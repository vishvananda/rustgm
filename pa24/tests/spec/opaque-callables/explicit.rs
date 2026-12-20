trait Source {
    fn take(&mut self) -> u8;
}
impl Source for u8 {
    fn take(&mut self) -> u8 {
        *self
    }
}
trait FromByte {
    fn build(value: u8) -> Self;
}
impl FromByte for u8 {
    fn build(value: u8) -> Self {
        value
    }
}
impl FromByte for u16 {
    fn build(value: u8) -> Self {
        value as u16
    }
}
trait Parser<I, O> {
    fn read(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Parser<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}
fn parse<I: Source, O: FromByte>(input: &mut I) -> O {
    O::build(input.take())
}
struct Pair<A, B> {
    left: A,
    right: B,
}
fn parsers<I: Source>() -> Pair<impl Parser<I, u8>, impl Parser<I, u16>> {
    Pair {
        left: parse::<I, u8>,
        right: parse::<I, u16>,
    }
}
fn main() {
    let mut both = parsers::<u8>();
    let mut byte = 21;
    let a = both.left.read(&mut byte);
    let b = both.right.read(&mut byte);
    let _ = 1 / ((a as u16 + b == 42) as u8);
}
