trait Values {
    type Item;
}
struct Reader<'a>(&'a u32);
struct Wrap<T>(T);
impl<'a> Values for Reader<'a> {
    type Item = Wrap<&'a u16>;
}
fn accept<C: Values>(_: &C, item: C::Item) -> C::Item {
    item
}
fn read(reader: &Reader, data: Wrap<&u16>) -> &'static u16 {
    accept(reader, data).0
}
fn main() {}
