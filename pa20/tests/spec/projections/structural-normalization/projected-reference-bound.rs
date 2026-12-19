trait Element {
    type Word;
}
struct Cell<W>(W);
struct Byte;
impl Element for Byte {
    type Word = u8;
}

impl<T: Element> Element for &T {
    type Word = T::Word;
}

fn view<'a, T: Element + 'a>(source: &'a [Cell<<&'a T as Element>::Word>]) -> &'a [Cell<T::Word>]
where
    &'a T: Element,
{
    source
}

fn main() {}
