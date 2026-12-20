trait Parser<I, O> {
    fn run(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Parser<I, O> for F {
    fn run(&mut self, i: &mut I) -> O {
        self(i)
    }
}
fn find<'a, O, P: Parser<&'a u8, O>, F: Fn() -> P>(mut tokens: &'a u8, factory: F) -> (O, &'a u8) {
    (factory().run(&mut tokens), tokens)
}
fn works<'a>(tokens: &'a u8, words: &'static [u8]) -> (&'static u8, &'a u8) {
    find(tokens, || move |input: &mut &'a u8| *input)
}
fn main() {
    let value = 7;
    let out = works(&value, &[7]);
    let _ = 1 / ((*out.0 == 7 && *out.1 == value) as u8);
}
