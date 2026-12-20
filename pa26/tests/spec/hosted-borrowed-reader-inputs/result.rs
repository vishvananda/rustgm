trait Read<I, O> {
    fn read(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}
fn take<I, O>(i: &mut I, mut f: impl Read<I, O>) -> O {
    f.read(i)
}
struct Input<'a>(&'a [u8]);
fn read<'a>(i: &mut Input<'a>, xs: &'a [u8]) -> &'a [u8] {
    let _ = i;
    xs
}
fn parse(xs: &[u8]) -> &[u8] {
    let mut i = Input(xs);
    take(&mut i, |i: &mut _| read(i, xs))
}
fn main() {
    let _ = 1 / ((parse(&[3, 5])[1] == 5) as u8);
}
