trait Read<I, O>: Sized {
    fn read(&mut self, value: &mut I) -> O;
    fn discard(self) -> Discard<Self, I, O> {
        Discard(self, Mark::Empty)
    }
}
enum Mark<T> {
    Empty,
    Full(T),
}
struct Discard<P, I, O>(P, Mark<(I, O)>);
impl<P: Read<I, O>, I, O> Read<I, ()> for Discard<P, I, O> {
    fn read(&mut self, input: &mut I) {
        self.0.read(input);
    }
}
trait Source {
    type Tail;
    fn last(&self) -> Self::Tail;
}
impl<'a> Source for &'a u8 {
    type Tail = &'a u8;
    fn last(&self) -> Self::Tail {
        *self
    }
}
struct Token<T>(T);
impl<I: Source, T> Read<I, I::Tail> for Token<T> {
    fn read(&mut self, input: &mut I) -> I::Tail {
        input.last()
    }
}
fn token<T, I: Source>(tag: T) -> impl Read<I, I::Tail> {
    Token(tag)
}
fn get<'a, O, P: Read<&'a u8, O>, F: Fn() -> P>(mut input: &'a u8, make: F) -> O {
    make().read(&mut input)
}
fn escape<'a, 'b>(x: &'a u8) -> &'b u8 {
    get(x, || token(&3u8))
}
fn main() {
    let n = 7u8;
    let v = get(&n, || token(&3u8));
    let _ = 1 / ((*v == 7) as u8);
}
