trait Reader<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
    fn map<F: FnMut(O) -> T, T>(self, f: F) -> Mapped<Self, F, O> {
        Mapped(self, f, Marker::Empty)
    }
}
enum Marker<T> {
    Empty,
    Value(T),
}
struct Mapped<P, F, O>(P, F, Marker<O>);
impl<I, O, T, P: Reader<I, O>, F: FnMut(O) -> T> Reader<I, T> for Mapped<P, F, O> {
    fn read(&mut self, input: &mut I) -> T {
        (self.1)(self.0.read(input))
    }
}
struct Span {
    end: u8,
}
struct Position;
impl Reader<u8, Span> for Position {
    fn read(&mut self, input: &mut u8) -> Span {
        Span { end: *input }
    }
}
trait Start {
    fn start() -> Self;
}
impl Start for () {
    fn start() -> Self {}
}
impl Start for u8 {
    fn start() -> Self {
        7
    }
}
fn pair<I, T, A: Start>(p: impl Reader<I, T>) -> impl Reader<I, (A, (u8, T))> {
    p.map(|value| (A::start(), (2, value)))
}
fn take<I, O>(input: &mut I, mut p: impl Reader<I, O>) -> O {
    p.read(input)
}
fn main() {
    let mut x = 6u8;
    let mut parsed = take(&mut x, pair(Position).map(|((), (_, part))| part));
    parsed.end += 1;
    let _ = 1 / ((parsed.end == 7) as u8);
}
