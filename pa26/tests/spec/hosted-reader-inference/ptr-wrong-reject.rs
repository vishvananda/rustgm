struct Input<'a>(&'a u8);
trait Parser<I, O> {
    fn run(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Parser<I, O> for F {
    fn run(&mut self, input: &mut I) -> O {
        self(input)
    }
}
fn take<'a, O>(input: &'a u8, mut p: impl Parser<Input<'a>, O>) -> (O, &'a u8) {
    (p.run(&mut Input(input)), input)
}
fn check<'a>(token: &'a u8, f: fn(&mut Input<'a>) -> u8) -> bool {
    let pair: (u32, &u8) = take(token, f);
    *pair.1 == 7
}
fn byte(input: &mut Input<'_>) -> u8 {
    *input.0
}
fn main() {
    let _ = 1 / (check(&7, byte) as u8);
}
