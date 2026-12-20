trait Read<I, O> {
    fn read(&mut self, input: &mut I) -> Result<O, ()>;
}
impl<I, O, F: FnMut(&mut I) -> Result<O, ()>> Read<I, O> for F {
    fn read(&mut self, input: &mut I) -> Result<O, ()> {
        self(input)
    }
}
struct Input<'a>(&'a [u8]);
fn apply<'a, O>(xs: &'a [u8], mut f: impl Read<Input<'a>, O>) -> Option<(O, &'a [u8])> {
    let a = f.read(&mut Input(xs)).ok()?;
    Some((a, &xs[1..]))
}
fn value<'a>(i: &mut Input<'a>) -> Result<&'a [u8], ()> {
    Ok(i.0)
}
fn parse<'a>(xs: &'a [u8]) -> Option<usize> {
    let (a, b) = apply(
        xs,
        move |i: &mut Input<'a>| if xs.len() > 0 { value(i) } else { Err(()) },
    )?;
    Some(a.len() + b.len())
}
fn main() {
    assert_eq!(parse(&[1, 2]), Some(3));
}
