trait Read<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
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

struct Input<'a>(&'a [u8]);
struct Cut<'a>(&'a [u8]);
fn probe<'a, O>(data: &'a [u8], mut parser: impl Read<Input<'a>, O>) -> O {
    parser.read(&mut Input(data))
}
fn word<'a>(input: &mut Input<'a>) -> &'a [u8] {
    input.0
}
fn keep(data: &[u8]) -> &'static [u8] {
    if data[0] == 5 { &[8] } else { &[] }
}
fn parse(data: &[u8]) -> Cut<'_> {
    probe(data, word.map(|data| Cut(keep(data))))
}
fn main() {
    let data = [5u8, 9];
    let cut = parse(&data);
    let _ = 1 / ((cut.0[0] == 8) as u8);
}
