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
impl<'a> Input<'a> {
    fn new(xs: &'a [u8]) -> Self {
        Self(xs)
    }
}
fn read<'a>(i: &mut Input<'a>, xs: &'a [u8]) -> u8 {
    i.0[0] + xs[1]
}
fn parse(xs: &[u8]) -> u8 {
    let mut i = Input::new(xs);
    take(&mut i, |i: &mut _| read(i, xs))
}
fn main() {
    let _ = 1 / ((parse(&[3, 5]) == 8) as u8);
}
