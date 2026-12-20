trait Read<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
    fn taken(self) -> Taken<Self, I, O> {
        Taken(self, Never::Empty)
    }
    fn map<R, G: FnMut(O) -> R>(self, g: G) -> Map<Self, G, I, O, R> {
        Map(self, g, Never::Empty)
    }
}
enum Never<T> {
    Empty,
    Used(T),
}
struct Map<F, G, I, O, R>(F, G, Never<(I, O, R)>);
impl<I, O, F: Read<I, O>, R, G: FnMut(O) -> R> Read<I, R> for Map<F, G, I, O, R> {
    fn read(&mut self, i: &mut I) -> R {
        (self.1)(self.0.read(i))
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}

trait Stream {
    type Part;
    fn part(&self) -> Self::Part;
}
impl<'a> Stream for &'a [u8] {
    type Part = &'a [u8];
    fn part(&self) -> Self::Part {
        *self
    }
}
struct Taken<F, I, O>(F, Never<(I, O)>);
impl<F: Read<I, O>, I: Stream, O> Read<I, (O, I::Part)> for Taken<F, I, O> {
    fn read(&mut self, i: &mut I) -> (O, I::Part) {
        (self.0.read(i), i.part())
    }
}
struct Prefix {
    n: u8,
}
fn prefix(i: &mut &[u8]) -> Prefix {
    Prefix { n: i[0] }
}
fn parse<'a>(i: &mut &'a [u8]) -> (u8, &'a [u8]) {
    prefix
        .taken()
        .map(|(p, t): (Prefix, &'a [u8])| (p.n, t))
        .read(i)
}
fn main() {
    let mut data: &[u8] = &[7u8];
    let (n, t) = parse(&mut data);
    let _ = 1 / ((n == 7 && t[0] == 7) as u8);
}
