trait Field {
    type Item;
}
trait Row {
    type Cell: Field;
}
trait Table {
    type Row: Row;
}
struct Reader<R>(R, u8);
impl<R: Row> Reader<R> {
    fn visit(&mut self, _item: &<R::Cell as Field>::Item) {
        self.1 = 42;
    }
}
struct Source<T: Table>(Reader<T::Row>);
impl<T: Table> Field for Source<T> {
    type Item = <<T::Row as Row>::Cell as Field>::Item;
}
impl<T: Table> Source<T> {
    fn visit(&mut self, value: &<Self as Field>::Item) {
        self.0.visit(&true);
    }
}
struct Data;
impl Table for Data {
    type Row = Data;
}
impl Row for Data {
    type Cell = Data;
}
impl Field for Data {
    type Item = bool;
}
fn main() {
    let mut source = Source::<Data>(Reader(Data, 0));
    source.visit(&true);
    let _ = 1 / ((source.0.1 == 42) as u8);
}
