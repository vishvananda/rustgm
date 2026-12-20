trait Stream {
    type Token;
    fn take(&mut self) -> Self::Token;
}
struct Tokens<'a, T>(&'a T);
impl<'a, T> Stream for Tokens<'a, T> {
    type Token = &'a T;
    fn take(&mut self) -> Self::Token {
        self.0
    }
}
enum Outcome<O, E> {
    Ok(O),
    Err(E),
}
trait Parser<I, O, E> {
    fn parse_next(&mut self, input: &mut I) -> Outcome<O, E>;
}
impl<I: Stream, O, E, F: FnMut(&mut I) -> Outcome<O, E>> Parser<I, O, E> for F {
    fn parse_next(&mut self, input: &mut I) -> Outcome<O, E> {
        self(input)
    }
}
fn any<I: Stream, E>(input: &mut I) -> Outcome<I::Token, E> {
    Outcome::Ok(input.take())
}
fn check<'a>(input: &mut Tokens<'a, u8>) -> &'static u8 {
    let value: Outcome<&u8, bool> = any.parse_next(input);
    match value {
        Outcome::Ok(x) => x,
        Outcome::Err(_) => &42,
    }
}
fn main() {
    let _ = 1 / ((*check(&mut Tokens(&42u8)) == 42) as u8);
}
