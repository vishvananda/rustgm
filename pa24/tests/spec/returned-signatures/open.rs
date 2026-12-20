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
enum R<T, E> {
    Ok(T),
    Err(E),
}
fn works<'a>(tokens: &'a u8, words: &'static [u8]) -> (R<bool, u8>, &'a u8) {
    find(tokens, || {
        move |input: &mut &'a u8| R::Ok(**input == words[0])
    })
}
fn main() {
    let value = 7;
    let out = works(&value, &[7]);
    let _ = 1
        / (((match out.0 {
            R::Ok(ok) => ok,
            _ => false,
        }) && *out.1 == value) as u8);
}
