trait Element {
    type Word;
}
struct Cell<W>(W);
struct Byte;
impl Element for Byte {
    type Word = u8;
}

impl<T: Element> Element for [T; 2] {
    type Word = T::Word;
}

fn view<T: Element>(source: &[Cell<<[T; 2] as Element>::Word>]) -> &[Cell<T::Word>] {
    source
}

fn main() {
    let source = [Cell(19u8), Cell(42u8)];
    let words = view::<Byte>(&source);
    let _ = 1 / ((words[1].0 == 42) as u32);
}
