trait Read<I, O> {
    fn read(&mut self, input: &I) -> O;
}
impl<I, O, F: FnMut(&I) -> O> Read<I, O> for F {
    fn read(&mut self, input: &I) -> O {
        self(input)
    }
}
fn take<I, O>(i: &I, mut f: impl Read<I, O>) -> O {
    f.read(i)
}
struct Input<'a>(&'a [u8]);
fn read<'a>(i: &Input<'a>, xs: &'a [u8]) -> u8 {
    i.0[0] + xs[1]
}
fn parse(xs: &[u8]) -> u8 {
    let i = Input(xs);
    take(&i, |i: &_| read(i, xs))
}
fn main() {
    let _ = 1 / ((parse(&[3, 5]) == 8) as u8);
}
