struct Input<'a>(&'a [u8]);
enum Parse<T, E> {
    Good(T),
    Bad(E),
    Empty,
}
trait Read<I, O, E> {
    fn read(&mut self, i: &mut I) -> Parse<O, E>;
}
impl<I, O, E, F: FnMut(&mut I) -> Parse<O, E>> Read<I, O, E> for F {
    fn read(&mut self, i: &mut I) -> Parse<O, E> {
        self(i)
    }
}
fn wrap<I, O, E>(f: impl Read<I, O, E>) -> impl Read<I, O, E> {
    f
}
fn empty<I, O, E>(_: &mut I) -> Parse<O, E> {
    Parse::Empty
}
fn word<'a>(i: &mut Input<'a>) -> Parse<&'a u8, u8> {
    Parse::Good(&i.0[0])
}
fn parse<'a>(ok: bool, i: &mut Input<'a>) -> Parse<&'a u8, u8> {
    wrap(move |t: &mut Input<'a>| match ok {
        true => word.read(t),
        false => empty::<_, &'a u8, _>.read(t),
    })
    .read(i)
}
fn main() {
    let x = match parse(true, &mut Input(&[7u8])) {
        Parse::Good(v) => *v,
        _ => 0,
    };
    let _ = 1 / ((x == 7) as u8);
    let mut input = Input(&[8u8]);
    let y = match parse(false, &mut input) {
        Parse::Empty => 1,
        _ => 0,
    };
    let _ = 1 / y;
}
