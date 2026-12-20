struct Data<T>(T);
trait Parser<I, O> {
    fn read(&mut self, input: &mut I) -> Data<O>;
}
impl<'a, O, F> Parser<&'a Row, O> for F
where
    F: FnMut(&mut &'a Row) -> Data<O>,
{
    fn read(&mut self, input: &mut &'a Row) -> Data<O> {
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
fn pick(input: &mut &Row) -> u8 {
    let row = copy.read(input).0;
    row.get()
}
fn main() {
    let a = Row { tag: 1 };
    let _ = 1 / ((pick(&mut &a) == 1) as u8);
}
