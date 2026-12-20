use std::marker::PhantomData;

trait Reader<I, O, E>: Sized {
    fn read(&mut self, input: &mut I) -> Result<O, E>;

    fn count(self) -> Count<Self, I, O, E> {
        Count(self, PhantomData)
    }
}

struct Count<P, I, O, E>(P, PhantomData<(I, O, E)>);

impl<P: Reader<I, O, E>, I, O, E> Reader<I, usize, E> for Count<P, I, O, E> {
    fn read(&mut self, input: &mut I) -> Result<usize, E> {
        self.0.read(input)?;
        Ok(1)
    }
}

impl<'a> Reader<&'a str, char, ()> for char {
    fn read(&mut self, input: &mut &'a str) -> Result<char, ()> {
        *input = input.strip_prefix(*self).ok_or(())?;
        Ok(*self)
    }
}

fn wrap<'a, P, O, E>(p: P) -> impl Reader<&'a str, O, E>
where
    P: Reader<&'a str, O, E>,
{
    p
}

#[cfg(not(wrong))]
type Error = ();
#[cfg(wrong)]
type Error = u8;

fn read(input: &mut &str) -> Result<usize, Error> {
    wrap('/').count().read(input)
}

fn main() {
    let text = String::from("/one");
    let mut input = text.as_str();
    assert_eq!(read(&mut input), Ok(1));
    assert_eq!(input, "one");
    assert_eq!(read(&mut input), Err(Error::default()));
}
