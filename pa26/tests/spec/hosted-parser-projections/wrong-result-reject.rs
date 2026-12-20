trait Read<I, O, E>: Sized {
    fn read(&mut self, input: &mut I) -> Result<O, E>;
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
    type Part = &'a u8;
    fn part(&self) -> Self::Part {
        &self.0[0]
    }
}

fn any<I: Stream, E: Fault<I>>(input: &mut I) -> Result<I::Part, E> {
    Ok(input.part())
}
fn copy<T: Copy>(x: &T) -> T {
    *x
}

struct Repeat<F: Read<I, O, E>, I: Stream, O, A: Collect<O>, E: Fault<I>>(F, Never<(I, O, A, E)>);
trait Collect<T> {
    fn push(&mut self, x: T);
}
impl<T> Collect<T> for Vec<T> {
    fn push(&mut self, x: T) {
        Vec::push(self, x)
    }
}
fn repeat<I: Stream, O, E: Fault<I>, A: Collect<O>, F: Read<I, O, E>>(
    f: F,
) -> Repeat<F, I, O, A, E> {
    Repeat(f, Never::Empty)
}
impl<I: Stream, O, E: Fault<I>, A: Collect<O> + Default, F: Read<I, O, E>> Read<I, A, E>
    for Repeat<F, I, O, A, E>
{
    fn read(&mut self, i: &mut I) -> Result<A, E> {
        let mut a = A::default();
        a.push(self.0.read(i)?);
        Ok(a)
    }
}
fn parse<'a>(input: &mut Input<'a>) -> Result<Vec<u16>, ()> {
    let xs = repeat::<_, _, _, Vec<_>, _>(any.map(Clone::clone)).read(input)?;
    Ok(xs)
}
fn main() {
    let mut data = Input(&[7u8]);
    let n = parse(&mut data).unwrap();
    let _ = 1 / ((n[0] == 7) as u8);
}
