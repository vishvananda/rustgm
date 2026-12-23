trait Values {
    type Item;
}
struct Reader<'a>(&'a u32);
struct Wrap<T>(T);
impl<'a> Values for Reader<'a> {
    type Item = Wrap<&'a u16>;
}
fn accept<C: Values>(_: &mut C, item: C::Item) -> C::Item {
    item
}
fn read(reader: &mut Reader, data: Wrap<&u16>) {
    let _ = accept(reader, data);
}
fn main() {}
