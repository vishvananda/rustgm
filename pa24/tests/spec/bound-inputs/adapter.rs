enum Slot<T> {
    Empty,
    Full(T),
}
struct Reader<F, I, O>(F, Slot<(I, O)>);

trait Parse<I, O>: Sized {
    fn reader(self) -> Reader<Self, I, O> {
        Reader(self, Slot::Empty)
    }
    fn tag(&self) -> u8 {
        1
    }
}

impl<I, O, F: FnMut(&mut I) -> O> Parse<I, O> for F {}

trait Chunk {
    type Part;
}
impl Chunk for u16 {
    type Part = u16;
}

impl<F: Parse<I, O>, I: Chunk, O> Parse<I, (O, I::Part)> for Reader<F, I, O> {}

trait Tag {
    fn tag(&self) -> u8 {
        2
    }
}
impl<F, I, O> Tag for Reader<F, I, O> {}

fn first(input: &mut &[u8]) -> u8 {
    input[0]
}

fn read(input: &mut u8) -> u8 {
    *input
}

fn main() {
    let reader = first.reader();
    let mut bytes: &[u8] = &[7, 8];
    let _ = 1 / ((reader.0(&mut bytes) == 7 && read.reader().tag() == 2) as u8);
}
