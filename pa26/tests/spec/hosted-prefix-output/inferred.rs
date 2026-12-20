trait Read<I, O, E> {
    fn read(&mut self, input: &mut I) -> Result<O, E>;
}
impl<I, O, E, F: FnMut(&mut I) -> Result<O, E>> Read<I, O, E> for F {
    fn read(&mut self, input: &mut I) -> Result<O, E> {
        self(input)
    }
}
struct Input<'a>(&'a [u8]);
fn apply<'a, O, E>(xs: &'a [u8], mut f: impl Read<Input<'a>, O, E>) -> Option<(O, &'a [u8])> {
    let a = f.read(&mut Input(xs)).ok()?;
    Some((a, &xs[1..]))
}
fn value<'a>(i: &mut Input<'a>) -> Result<&'a [u8], ()> {
    Ok(i.0)
}
fn parse<'a>(xs: &'a [u8]) -> Option<usize> {
    let (a, b) = apply(xs, |i: &mut Input<'a>| value(i))?;
    Some(a.len() + b.len())
}
fn main() {
    assert_eq!(parse(&[1, 2]), Some(3));
}
