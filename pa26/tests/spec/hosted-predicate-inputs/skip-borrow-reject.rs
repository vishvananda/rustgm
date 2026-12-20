trait Read<I, O>: Sized {
    fn read(&mut self, i: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, i: &mut I) -> O {
        self(i)
    }
}
struct Cursor<'a>(&'a u8);
fn word<'a>(c: &mut Cursor<'a>) -> &'a u8 {
    c.0
}
fn skip<'a>() -> impl Read<Cursor<'a>, &'a u8> {
    |c: &mut Cursor<'a>| c.0
}
fn peek<I, O, F: Read<I, O>>(p: F) -> impl Read<I, O> {
    p
}
fn words<'a>(c: &mut Cursor<'a>) -> (&'static u8, &'a u8) {
    peek(move |input: &mut _| (skip().read(input), skip().read(input))).read(c)
}
fn main() {
    let n = 7;
    let v = words(&mut Cursor(&n));
    let _ = 1 / ((*v.0 == 7) as u8);
}
