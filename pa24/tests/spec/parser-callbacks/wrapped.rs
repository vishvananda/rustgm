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

struct Maybe<T>(T);
impl<T> Maybe<T> {
    fn get(self, other: T) -> T {
        self.0
    }
}
fn opt<I, O, F: Read<I, O>>(mut f: F) -> impl Read<I, Maybe<O>> {
    move |i: &mut I| Maybe(f.read(i))
}
fn number(i: &mut &[u8]) -> u8 {
    i[0]
}
fn parse(i: &mut &[u8]) -> i32 {
    let v = opt(number).apply(|n| n.get(1) as i32, i);
    v
}
fn main() {
    let mut data: &[u8] = &[7u8];
    let _ = 1 / ((parse(&mut data) == 7) as u8);
}
