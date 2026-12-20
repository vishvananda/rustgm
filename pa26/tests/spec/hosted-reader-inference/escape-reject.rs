trait Source {
    type Tail;
    fn end(&self) -> Self::Tail;
}
impl<'a> Source for &'a u8 {
    type Tail = &'a u8;
    fn end(&self) -> Self::Tail {
        *self
    }
}
enum Mark<T> {
    Empty,
    Full(T),
}
trait Parser<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
    fn discard(self) -> Discard<Self, I, O> {
        Discard(self, Mark::Empty)
    }
    fn map<F: FnMut(O) -> T, T>(self, f: F) -> Mapped<Self, F, I, O, T> {
        Mapped(self, f, Mark::Empty)
    }
}
struct Discard<P, I, O>(P, Mark<(I, O)>);
impl<P: Parser<I, O>, I, O> Parser<I, ()> for Discard<P, I, O> {
    fn read(&mut self, input: &mut I) {
        self.0.read(input);
    }
}
struct Mapped<P, F, I, O, T>(P, F, Mark<(I, O, T)>);
impl<I, O, F: FnMut(O) -> T, T, P: Parser<I, O>> Parser<I, T> for Mapped<P, F, I, O, T> {
    fn read(&mut self, input: &mut I) -> T {
        (self.1)(self.0.read(input))
    }
}
impl<I, F: FnMut(&mut I) -> O, O> Parser<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}
impl<I, S: Parser<I, O>, R: Parser<I, T>, O, T> Parser<I, (O, T)> for (S, R) {
    fn read(&mut self, input: &mut I) -> (O, T) {
        (self.0.read(input), self.1.read(input))
    }
}
fn byte(input: &mut &u8) -> u8 {
    **input
}
fn tail<I: Source>(input: &mut I) -> I::Tail {
    input.end()
}
fn find<'a, O, P: Parser<&'a u8, O>, F: Fn() -> P>(mut tokens: &'a u8, f: F) -> O {
    f().read(&mut tokens)
}
fn split<'a, O, P: Parser<&'a u8, O>, F: Fn() -> P + Copy>(tokens: &'a u8, make: F) -> O {
    find(tokens, || (make(), tail).map(|(parsed, _)| parsed))
}
fn main() {
    let n = 7;
    let (_, rest): (u8, &'static u8) = split(&n, || (byte, tail));
    let _ = *rest;
}
