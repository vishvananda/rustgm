struct Field<'a>(&'a u8);
struct Writer<'a, W>(&'a mut W);
impl<'a, W> Writer<'a, W> {
    fn record(&mut self, entry: Field<'static>) -> u8 {
        *entry.0
    }
    fn apply<T>(&mut self, value: T, f: impl Fn(&mut Self, T) -> u8) -> u8 {
        f(self, value)
    }
    fn run(&mut self, value: &u8) -> u8 {
        self.apply(Field(value), Writer::record)
    }
}
fn main() {
    let mut slot = 0u8;
    let n = Writer(&mut slot).run(&65);
    let _ = 1 / ((n == 65) as u8);
}
