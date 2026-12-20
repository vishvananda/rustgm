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
enum Shape<'a> {
    Add { data: &'a [u8], n: u32 },
    Other,
}
fn alt<I, O, A: Read<I, O>, B: Read<I, O>>(both: (A, B)) -> impl Read<I, O> {
    both.0
}
fn probe<'a, O>(data: &'a [u8], mut parser: impl Read<Input<'a>, O>) -> O {
    parser.read(&mut Input(data))
}
fn pair<'a>(i: &mut Input<'a>) -> (&'a [u8], u32) {
    (i.0, 3)
}
fn other<'a>(_: &mut Input<'a>) -> Shape<'a> {
    Shape::Other
}
fn parse(data: &[u8]) -> Shape<'_> {
    probe(
        data,
        alt((
            pair.map(|(data, n)| Shape::Add { data, n }),
            alt((other, other)),
        )),
    )
}
fn main() {
    let data = [5u8, 8];
    let result = match parse(&data) {
        Shape::Add { data, n } => data[1] as u32 + n,
        Shape::Other => 0,
    };
    let _ = 1 / ((result == 11) as u8);
}
