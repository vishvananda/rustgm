struct Data<T>(T);
trait Parser<I, O> {
    fn read(&mut self, input: &mut I) -> Data<O>;
}
impl<I, O, F> Parser<I, O> for F
where
    F: FnMut(&mut I) -> Data<O>,
{
    fn read(&mut self, input: &mut I) -> Data<O> {
        self(input)
    }
}
struct Row {
    tag: u8,
}
impl Row {
    fn get(&self) -> u8 {
        self.tag
    }
}
fn copy<'a>(x: &mut &'a Row) -> Data<&'a Row> {
    Data(*x)
}
fn pick<'a, 'b: 'a>(input: &mut &'b Row) -> &'a Row {
    let row = copy.read(input).0;
    row
}
fn main() {
    let a = Row { tag: 1 };
    let _ = 1 / ((pick(&mut &a).get() == 1) as u8);
}
