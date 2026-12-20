trait Value {
    fn read(self) -> u8;
}
impl Value for u8 {
    fn read(self) -> u8 {
        self
    }
}
trait Source {
    type Item;
    fn item(self) -> Self::Item;
}
struct Row<T>(T);
impl<T> Source for Row<T> {
    type Item = T;
    fn item(self) -> T {
        self.0
    }
}
fn read<T: Value>(source: impl Source<Item = T>) -> u8 {
    source.item().read()
}
fn main() {
    let _ = 1 / ((read(Row(42u8)) == 42) as u8);
}
