trait Source {
    type Tail;
    fn end(&self) -> Self::Tail;
}
impl<'a> Source for &'a u8 {
    type Tail = &'a u8;
    fn end(&self) -> Self::Tail {
        let _ = 1 / ((**self == 7) as u8);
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
}
struct Discard<P, I, O>(P, Mark<(I, O)>);
impl<P: Parser<I, O>, I, O> Parser<I, ()> for Discard<P, I, O> {
    fn read(&mut self, input: &mut I) {
        self.0.read(input);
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

fn first<'a>() -> impl Parser<&'a u8, u8> {
    byte
}
fn get(n: &u8) -> bool {
    find(n, || (first(), tail.discard()).discard())
}
fn main() {
    let n = 7;
    get(&n);
}
