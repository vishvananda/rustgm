trait Reader<I, O> {
    fn read(&mut self, input: &mut I) -> Option<O>;
    fn map<F: FnMut(O) -> T, T>(self, f: F) -> Mapped<Self, F, O>
    where
        Self: Sized,
    {
        Mapped(self, f, core::marker::PhantomData)
    }
}
struct Mapped<P, F, O>(P, F, core::marker::PhantomData<O>);
impl<I, O, T, P: Reader<I, O>, F: FnMut(O) -> T> Reader<I, T> for Mapped<P, F, O> {
    fn read(&mut self, input: &mut I) -> Option<T> {
        let out = self.0.read(input)?;
        Some((self.1)(out))
    }
}
struct Span {
    end: usize,
}
struct Exclaim;
impl Reader<&str, Span> for Exclaim {
    fn read(&mut self, input: &mut &str) -> Option<Span> {
        if input.ends_with('!') {
            Some(Span { end: 0 })
        } else {
            None
        }
    }
}
trait Start {
    fn start() -> Self;
}
impl Start for () {
    fn start() -> Self {
        ()
    }
}
impl Start for u8 {
    fn start() -> Self {
        7
    }
}
fn repeat<I, T, A: Start>(p: impl Reader<I, T>) -> impl Reader<I, (A, T)> {
    p.map(|v| (A::start(), v))
}
fn take<I, O>(input: &mut I, mut p: impl Reader<I, O>) -> Option<O> {
    p.read(input)
}
fn parser<'a>() -> impl Reader<&'a str, Span> {
    Exclaim
}
fn note(input: &mut &str) -> Option<Span> {
    let mut parsed = take(input, repeat(parser()).map(|((), parsed)| parsed))?;
    parsed.end = 1;
    Some(parsed)
}
fn main() {
    let mut text = "ok!";
    assert_eq!(note(&mut text).unwrap().end, 1);
}
