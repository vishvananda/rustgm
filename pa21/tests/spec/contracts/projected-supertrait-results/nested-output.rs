trait Read<A> {
    type Result;
    fn read(self, input: A) -> Self::Result;
}
trait Reader: for<'a> Read<&'a Self::Input, Result = Self> + Sized {
    type Input;
}
trait Entry: Reader<Input = Self> + Copy {}
trait Row {
    type Item: Entry;
}
trait Table {
    type Row: Row;
}
fn read_twice<T: Table>(
    first: <T::Row as Row>::Item,
    second: &<T::Row as Row>::Item,
) -> <T::Row as Row>::Item {
    first.read(second).read(second)
}
struct Bytes;
impl Table for Bytes {
    type Row = Bytes;
}
impl Row for Bytes {
    type Item = u8;
}
impl<'a> Read<&'a u8> for u8 {
    type Result = u8;
    fn read(self, input: &'a u8) -> u8 {
        *input
    }
}
impl Reader for u8 {
    type Input = u8;
}
impl Entry for u8 {}
fn main() {
    let item = read_twice::<Bytes>(0, &42);
    let _ = 1 / ((item == 42) as u8);
}
