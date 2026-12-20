trait Write {
    fn push(&mut self, n: u8);
}
impl Write for u8 {
    fn push(&mut self, n: u8) {
        *self = n
    }
}
struct Field<'a>(&'a u8);
struct Writer<'a, W>(&'a mut W);
trait Source {
    type Item;
    fn read(self) -> Self::Item;
}
struct Single<T>(T);
impl<T> Source for Single<T> {
    type Item = T;
    fn read(self) -> T {
        self.0
    }
}
impl<'a, W: Write> Writer<'a, W> {
    fn record(&mut self, entry: Field<'static>) {
        self.0.push(*entry.0)
    }
    fn apply<T>(&mut self, value: impl Source<Item = T>, f: impl Fn(&mut Self, T)) {
        f(self, value.read())
    }
    fn run(&mut self, value: &u8) {
        self.apply(Single(Field(value)), Writer::record)
    }
}
fn main() {
    let mut output = 0u8;
    Writer(&mut output).run(&65);
    let _ = 1 / ((output == 65) as u8);
}
