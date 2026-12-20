trait Read<I, O, E>: Sized {
    fn read(&mut self, input: &mut I) -> Result<O, E>;
    fn taken(self) -> Taken<Self, I, O, E> {
        Taken(self, Never::Empty)
    }
    fn map<R, G: FnMut(O) -> R>(self, g: G) -> Map<Self, G, I, O, R, E> {
        Map(self, g, Never::Empty)
    }
}
enum Never<T> {
    Empty,
    Used(T),
}
struct Map<F: Read<I, O, E>, G: FnMut(O) -> R, I, O, R, E>(F, G, Never<(I, O, R, E)>);
impl<I, O, E, F: Read<I, O, E>, R, G: FnMut(O) -> R> Read<I, R, E> for Map<F, G, I, O, R, E> {
    fn read(&mut self, i: &mut I) -> Result<R, E> {
        Ok((self.1)(self.0.read(i)?))
    }
}
impl<I: Stream, O, E, F: FnMut(&mut I) -> Result<O, E>> Read<I, O, E> for F {
    fn read(&mut self, input: &mut I) -> Result<O, E> {
        self(input)
    }
}

trait Fault<I> {}
impl<I> Fault<I> for () {}
trait Stream {
    type Part;
    fn part(&self) -> Self::Part;
}
struct Input<'a>(&'a [u8]);
impl<'a> Stream for Input<'a> {
    type Part = &'a [u8];
    fn part(&self) -> Self::Part {
        self.0
    }
}

fn rest<I: Stream, E: Fault<I>>(input: &mut I) -> Result<I::Part, E> {
    Ok(input.part())
}

impl<I, O, T, E, F: Read<I, O, E>, G: Read<I, T, E>> Read<I, (O, T), E> for (F, G) {
    fn read(&mut self, i: &mut I) -> Result<(O, T), E> {
        Ok((self.0.read(i)?, self.1.read(i)?))
    }
}
struct Taken<F: Read<I, O, E>, I, O, E>(F, Never<(I, O, E)>);
impl<I: Stream, O, E, F: Read<I, O, E>> Read<I, (O, I::Part), E> for Taken<F, I, O, E> {
    fn read(&mut self, i: &mut I) -> Result<(O, I::Part), E> {
        Ok((self.0.read(i)?, i.part()))
    }
}
fn prefix(i: &mut Input<'_>) -> Result<u8, ()> {
    Ok(i.0[0])
}
fn parse<'a>(i: &mut Input<'a>) -> Result<(u8, &'a [u8]), ()> {
    let ((p, r), t): ((u8, &[u8]), &[u8]) = (prefix, rest).taken().read(i)?;
    Ok((p + (r.is_empty() as u8), t))
}
fn main() {
    let mut data = Input(&[7u8]);
    let (n, t) = parse(&mut data).unwrap();
    assert_eq!((n, t[0]), (7, 7));
}
