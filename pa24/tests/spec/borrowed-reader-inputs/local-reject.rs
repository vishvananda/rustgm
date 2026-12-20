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
fn put<'a>(i: &mut Input<'a>, xs: &'a [u8]) -> u8 {
    i.0 = xs;
    i.0[1]
}
fn parse(i: &mut Input, _xs: &[u8]) -> u8 {
    let temp = [3u8, 5];
    take(i, |i: &mut _| put(i, &temp))
}
fn main() {
    let mut i = Input(&[1, 2]);
    let xs = [3u8, 5];
    let n = parse(&mut i, &xs);
    let _ = 1 / ((n == 5 && i.0[0] == 3) as u8);
}
