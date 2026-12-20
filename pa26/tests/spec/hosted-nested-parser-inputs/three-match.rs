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
fn word<'a>(i: &mut Input<'a>) -> &'a u8 {
    &i.0[0]
}

fn count(i: &mut Input<'_>) -> u8 {
    *word(i)
}
fn wrap<I, O>(f: impl Read<I, O>) -> impl Read<I, O> {
    f
}
fn kw<'a>() -> impl Read<Input<'a>, &'a u8> {
    word
}

impl<I, L, M, R, A: Read<I, L>, B: Read<I, M>, C: Read<I, R>> Read<I, (L, M, R)> for (A, B, C) {
    fn read(&mut self, i: &mut I) -> (L, M, R) {
        (self.0.read(i), self.1.read(i), self.2.read(i))
    }
}
fn parse<'a>(i: &mut Input<'a>) -> u8 {
    wrap(move |t: &mut _| match *word(t) {
        7 => (
            kw().map(|_| ()),
            wrap(kw()),
            wrap(|u: &mut Input<'a>| count(u)),
        )
            .map(|(_, _, n)| n)
            .read(t),
        _ => 0,
    })
    .read(i)
}
fn main() {
    let _ = 1 / ((parse(&mut Input(&[7u8])) == 7) as u8);
}
