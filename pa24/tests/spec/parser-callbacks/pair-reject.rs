trait Read<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
    fn apply<R, G: FnMut(O) -> R>(mut self, mut g: G, i: &mut I) -> R {
        g(self.read(i))
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}

struct Pair<T, U>(T, U);
fn pair<I, T, U, F: Read<I, T>, G: Read<I, U>>(mut f: F, mut g: G) -> impl Read<I, Pair<T, U>> {
    move |i: &mut I| Pair(f.read(i), g.read(i))
}
fn enabled(i: &mut &[u8]) -> bool {
    i[0] > 0
}
fn number(i: &mut &[u8]) -> u8 {
    i[0]
}
fn parse(i: &mut &[u8]) -> i32 {
    let v = pair(number, enabled).apply(|n| if n.0 { n.0 as i32 } else { 0 }, i);
    v
}
fn main() {
    let mut data: &[u8] = &[7u8];
    let _ = 1 / ((parse(&mut data) == 7) as u8);
}
