struct Input<'a>(&'a [u8]);
trait Read<I, O> {
    fn read(&mut self, i: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, i: &mut I) -> O {
        self(i)
    }
}
fn wrap<I, O>(f: impl Read<I, O>) -> impl Read<I, O> {
    f
}
fn word<'a>(i: &mut Input<'a>) -> &'a u8 {
    &i.0[0]
}
fn count(i: &mut Input<'_>) -> u8 {
    *word(i)
}

type Cursor<'s> = Input<'s>;
fn parse<'a>(i: &mut Input<'a>) -> u8 {
    wrap(move |t: &mut _| wrap(|u: &mut Cursor<'a>| count(u)).read(t)).read(i)
}
fn main() {
    let _ = 1 / ((parse(&mut Input(&[7u8])) == 7) as u8);
}
