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
fn pick(input: &mut &Row) -> &'static Row {
    let row = copy.read(input).0;
    row
}
fn main() {
    let row = Row { tag: 2 };
    let _ = pick(&mut &row).get();
}
