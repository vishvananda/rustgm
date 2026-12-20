trait Read<I, O>: Sized {
    fn read(&mut self, value: &mut I) -> O;
    fn discard(self) -> Discard<Self, I, O> {
        Discard(self, Mark::Empty)
    }
}
enum Mark<T> {
    Empty,
    Full(T),
}
struct Discard<P, I, O>(P, Mark<(I, O)>);
impl<P: Read<I, O>, I, O> Read<I, ()> for Discard<P, I, O> {
    fn read(&mut self, input: &mut I) {
        self.0.read(input);
    }
}
struct Fetch;
impl<'a> Read<&'a u8, &'a u8> for Fetch {
    fn read(&mut self, input: &mut &'a u8) -> &'a u8 {
        *input
    }
}
fn first<'a>() -> impl Read<&'a u8, &'a u8> {
    Fetch
}
fn second<'a>() -> impl Read<&'a u8, &'a u8> {
    Fetch
}
trait Pick<I, O> {
    fn pick(&mut self, input: &mut I) -> O;
}
impl<I, O, A: Read<I, O>, B: Read<I, O>> Pick<I, O> for (A, B) {
    fn pick(&mut self, input: &mut I) -> O {
        self.0.read(input);
        self.1.read(input)
    }
}
struct Branch<C>(C);
impl<I, O, C: Pick<I, O>> Read<I, O> for Branch<C> {
    fn read(&mut self, input: &mut I) -> O {
        self.0.pick(input)
    }
}
fn choose<I, O, C: Pick<I, O>>(parsers: C) -> impl Read<I, O> {
    Branch(parsers)
}
fn find<'a, P: Read<&'a u8, ()>, F: Fn() -> P + Copy>(mut input: &'a u8, make: F) -> u8 {
    make().read(&mut input);
    *input
}
fn split<'a>(input: &'a u8) -> u8 {
    find(input, || choose((first().discard(), second().discard())))
}
fn main() {
    let n = 7u8;
    let _ = 1 / ((split(&n) == 7) as u8);
}
