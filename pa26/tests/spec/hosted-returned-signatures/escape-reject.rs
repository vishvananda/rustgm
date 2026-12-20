struct Input<'a>(&'a u8);
trait Parser<I, O> {
    fn run(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Parser<I, O> for F {
    fn run(&mut self, i: &mut I) -> O {
        self(i)
    }
}
fn find<'a, O, P: Parser<Input<'a>, O>, F: Fn() -> P>(tokens: &'a u8, factory: F) -> (O, &'a u8) {
    (factory().run(&mut Input(tokens)), tokens)
}
fn works<'a>(tokens: &'a u8, words: &'static [u8]) -> (&'static u8, &'a u8) {
    find(tokens, || move |input: &mut Input<'a>| input.0)
}
fn main() {
    let value = 7;
    let out = works(&value, &[7]);
    let _ = 1 / ((*out.0 == 7 && *out.1 == value) as u8);
}
