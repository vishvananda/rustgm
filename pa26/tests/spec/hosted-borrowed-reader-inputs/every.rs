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
fn read<'a>(i: &mut Input<'a>, xs: &[u8]) -> u8 {
    i.0[0] + xs[1]
}
fn all<F>(mut f: F) -> u8
where
    F: for<'a> Read<Input<'a>, u8>,
{
    let xs = [3u8, 5];
    f.read(&mut Input(&xs))
}
fn parse(xs: &[u8]) -> u8 {
    all(|i: &mut Input| read(i, xs))
}
fn main() {
    let _ = 1 / ((parse(&[3, 5]) == 8) as u8);
}
