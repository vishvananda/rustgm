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
fn reverse<C: Values>(item: C::Item, _: &C) -> C::Item {
    item
}
fn read(reader: &Reader, data: Wrap<&u16>) -> u32 {
    let first = accept(reader, data);
    let second = reverse(first, reader);
    *reader.0 + *second.0 as u32
}
fn main() {
    let base = 7;
    let part = 35;
    let n = read(&Reader(&base), Wrap(&part));
    let _ = 1 / ((n == 42) as u8);
}
