trait Read {
    fn value(&self) -> u8;
}
trait Data: Read {}
struct Number(u8);
impl Read for Number {
    fn value(&self) -> u8 {
        self.0
    }
}
impl Data for Number {}
impl AsRef<dyn Read> for Box<dyn Data> {
    fn as_ref(&self) -> &(dyn Read + 'static) {
        &Number(22)
    }
}
struct Row {
    data: Box<dyn Data>,
}
struct Pass(fn(&dyn Data, &Row) -> u8, fn(&dyn Read) -> u8);
impl Pass {
    fn run(&self, row: &Row) {
        let first = (self.0)(row.data.as_ref(), row);
        let second = (self.1)(row.data.as_ref());
        println!("{first} {second}");
        #[cfg(ambiguous)]
        let _ = row.data.as_ref().value();
    }
}
fn main() {
    Pass(|data, _| data.value(), |base| base.value()).run(&Row {
        data: Box::new(Number(7)),
    });
}
