struct Row(u8);
impl Row {
    fn value(&self) -> u8 {
        self.0
    }
}

trait Source {
    type Tail;
    fn tail(&self) -> Self::Tail;
}
impl Source for bool {
    type Tail = u8;
    fn tail(&self) -> u8 {
        *self as u8
    }
}
impl<'a> Source for &'a Row {
    type Tail = &'a Row;
    fn tail(&self) -> &'a Row {
        *self
    }
}

trait Reader<I, O> {
    fn read(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Reader<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}
impl<I, A, B, F: Reader<I, A>, G: Reader<I, B>> Reader<I, (A, B)> for (F, G) {
    fn read(&mut self, input: &mut I) -> (A, B) {
        (self.0.read(input), self.1.read(input))
    }
}

fn first(input: &mut &Row) -> u8 {
    input.value()
}
fn rest<I: Source>(input: &mut I) -> I::Tail {
    input.tail()
}
fn scan<'a, O>(mut row: &'a Row, mut reader: impl Reader<&'a Row, O>) -> O {
    reader.read(&mut row)
}

fn read(row: &Row) -> u8 {
    let readers = (first, rest);
    let (tag, remaining) = scan(row, readers);
    let get = || remaining.value();
    tag + get()
}

fn main() {
    let row = Row(21);
    let _ = 1 / ((read(&row) == 42) as u8);
}
