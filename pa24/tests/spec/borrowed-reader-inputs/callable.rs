fn take<I, O>(i: &mut I, mut f: impl FnMut(&mut I) -> O) -> O {
    f(i)
}
struct Input<'a>(&'a [u8]);
fn read<'a>(i: &mut Input<'a>, xs: &'a [u8]) -> u8 {
    i.0[0] + xs[1]
}
fn parse(xs: &[u8]) -> u8 {
    let mut i = Input(xs);
    take(&mut i, |i: &mut _| read(i, xs))
}
fn main() {
    let _ = 1 / ((parse(&[3, 5]) == 8) as u8);
}
