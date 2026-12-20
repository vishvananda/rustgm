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
fn pick(input: &mut &Row) -> u8 {
    let row = Parser::<&Row, _>::read(&mut copy, input).0;
    row.get()
}
fn main() {
    let a = Row { tag: 1 };
    let _ = 1 / ((pick(&mut &a) == 1) as u8);
}
