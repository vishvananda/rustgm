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

fn opt<I, O, F: Read<I, O>>(mut f: F) -> impl Read<I, Option<O>> {
    move |i: &mut I| Some(f.read(i))
}
fn number(i: &mut &[u8]) -> u8 {
    i[0]
}
fn parse(i: &mut &[u8]) -> i32 {
    let v = opt(number)
        .map(|n: Option<u8>| n.unwrap_or(1) as i32)
        .read(i);
    v
}
fn main() {
    let mut data: &[u8] = &[7u8];
    let _ = 1 / ((parse(&mut data) == 7) as u8);
}
