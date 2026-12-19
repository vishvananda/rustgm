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

fn view<'a, T: Element + 'a>(source: &'a [Cell<<&'a T as Element>::Word>]) -> &'a [Cell<T::Word>] {
    source
}

fn main() {
    let source = [Cell(19u8), Cell(42u8)];
    let words = view::<Byte>(&source);
    let _ = 1 / ((words[1].0 == 42) as u32);
}
