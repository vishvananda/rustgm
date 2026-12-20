trait Column {
    type Item;
}
trait Row {
    type Cell: Column;
}
trait Table {
    type Row: Row;
}
trait Field {
    type Item;
}
trait Config {
    type Item;
    type Child;
}
struct Source<C: Config> {
    child: C::Child,
}
impl<C: Config> Field for Source<C> {
    type Item = C::Item;
}
struct ColumnReader<X>(X);
impl<X: Row> Config for ColumnReader<X> {
    type Item = <X::Cell as Column>::Item;
    type Child = u8;
}
type Reader<X> = Source<ColumnReader<X>>;
impl<X: Row> Reader<X> {
    fn visit(&mut self, _input: &<X::Cell as Column>::Item) {
        self.child = 42;
    }
}
struct RowReader<X>(X);
type Cell<X> = <<X as Table>::Row as Row>::Cell;
impl<X: Table> Config for RowReader<X> {
    type Item = <Cell<X> as Column>::Item;
    type Child = Reader<X::Row>;
}
type Input<X> = Source<RowReader<X>>;
impl<X: Table> Input<X> {
    fn visit(&mut self, input: &<Self as Field>::Item) {
        self.child.visit(input);
    }
}
struct Bytes;
impl Table for Bytes {
    type Row = Bytes;
}
impl Row for Bytes {
    type Cell = Bytes;
}
impl Column for Bytes {
    type Item = bool;
}
fn main() {
    let mut input = Input::<Bytes> {
        child: Reader::<Bytes> { child: 0 },
    };
    input.visit(&true);
    let _ = 1 / ((input.child.child == 42) as u8);
}
