struct Field<'a>(&'a u8);
struct Writer<'a, W>(&'a mut W);
impl<'a, W: std::fmt::Write> Writer<'a, W> {
    fn record(&mut self, entry: Field<'static>) {
        let _ = self.0.write_char(*entry.0 as char);
    }
    fn apply<T>(&mut self, iter: impl Iterator<Item = T>, f: impl Fn(&mut Self, T)) {
        for item in iter {
            f(self, item)
        }
    }
    fn run(&mut self, input: &[u8]) {
        let values = visit(input);
        self.apply(values.filter(|x| *x.0 > 0), Writer::record)
    }
}
fn visit<'a>(input: &'a [u8]) -> impl Iterator<Item = Field<'a>> + 'a {
    input.iter().map(Field)
}
fn main() {
    let mut output = String::new();
    Writer(&mut output).run(&[65, 0, 66]);
    assert_eq!(output, "AB");
}
