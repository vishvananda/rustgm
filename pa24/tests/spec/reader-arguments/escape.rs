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

fn rest<I: Source>(input: &mut I) -> I::Tail {
    input.tail()
}
fn scan<'a, O>(mut row: &'a Row, mut reader: impl Reader<&'a Row, O>) -> O {
    reader.read(&mut row)
}

fn read(row: &Row) -> &'static Row {
    let remaining = scan(row, rest);
    let _ = remaining.value();
    remaining
}

fn main() {
    let row = Row(21);
    let _ = read(&row);
}
