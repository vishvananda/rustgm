use std::marker::PhantomData;

trait Source {
    type Part;
    fn first(&mut self) -> Option<Self::Part>;
}

impl<'a> Source for &'a [u8] {
    type Part = &'a u8;
    fn first(&mut self) -> Option<&'a u8> {
        let (head, tail) = self.split_first()?;
        *self = tail;
        Some(head)
    }
}

fn piece<I: Source + Copy>(input: &mut I) -> Option<I> {
    let original = *input;
    input.first()?;
    Some(original)
}

trait Reader<I, O>: Sized {
    fn read(&mut self, i: &mut I) -> Option<O>;
    fn skip(self) -> Skip<Self, I, O> {
        Skip(self, PhantomData)
    }
}

impl<I, O, F: FnMut(&mut I) -> Option<O>> Reader<I, O> for F {
    fn read(&mut self, i: &mut I) -> Option<O> {
        self(i)
    }
}

struct Skip<F, I, O>(F, PhantomData<(I, O)>);

impl<F: Reader<I, O>, I, O> Reader<I, ()> for Skip<F, I, O> {
    fn read(&mut self, i: &mut I) -> Option<()> {
        self.0.read(i)?;
        Some(())
    }
}

fn consume(input: &mut &[u8]) -> Option<()> {
    #[cfg(not(escape))]
    {
        piece.skip().read(input)
    }
    #[cfg(escape)]
    {
        piece::<&'static [u8]>.skip().read(input)
    }
}

fn main() {
    let values = [17, 29];
    let mut s = &values[..];
    consume(&mut s).unwrap();
    assert_eq!(s, &[29]);
    consume(&mut s).unwrap();
    assert!(consume(&mut s).is_none());
}
