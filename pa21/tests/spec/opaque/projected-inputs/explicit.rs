trait Stream {
    type Slice;
    fn take(&mut self) -> Self::Slice;
}
impl<'a> Stream for &'a u8 {
    type Slice = &'a u8;
    fn take(&mut self) -> Self::Slice {
        *self
    }
}
enum Outcome<Value, Error> {
    Parsed(Value),
    Failed(Error),
}
trait Parser<Input, Value, Error> {
    fn parse_next(&mut self, input: &mut Input) -> Outcome<Value, Error>;
}
struct Literal(u8);
impl<Input: Stream, Error> Parser<Input, Input::Slice, Error> for Literal {
    fn parse_next(&mut self, input: &mut Input) -> Outcome<Input::Slice, Error> {
        Outcome::Parsed(input.take())
    }
}
fn literal<Input: Stream, Error>(n: u8) -> impl Parser<Input, Input::Slice, Error> {
    Literal(n)
}
fn parse(word: &u8) -> u8 {
    let mut input = word;
    let value: Outcome<&u8, bool> = literal::<&u8, bool>(1).parse_next(&mut input);
    match value {
        Outcome::Parsed(item) => *item,
        Outcome::Failed(_) => 0,
    }
}
fn main() {
    let _ = 1 / ((parse(&42) == 42) as u8);
}
