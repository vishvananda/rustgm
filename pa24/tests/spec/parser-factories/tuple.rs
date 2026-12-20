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
fn digit(s: &u8) -> u8 {
    *s
}
fn find<'a, O, P, F>(t: &'a [u8], make: F) -> O
where
    F: Fn() -> P,
    P: Read<Input<'a>, O>,
{
    make().read(&mut Input(t))
}
impl<I, O, P: Read<I, O>> Read<I, O> for (P,) {
    fn read(&mut self, i: &mut I) -> O {
        self.0.read(i)
    }
}
fn parse(t: &[u8]) -> u8 {
    find(t, || (word.map(digit),))
}
fn main() {
    let _ = 1 / ((parse(&[7u8]) == 7) as u8);
}
