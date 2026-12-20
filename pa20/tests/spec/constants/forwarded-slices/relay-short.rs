trait Source<'a> {
    type Item: 'static;
    const ITEMS: &'a [Self::Item];
}
trait Table {
    type Entry: 'static;
    const DATA: &'static [Self::Entry];
}
struct Adapter<'a, T: 'a>(&'a T);
impl<'a, T: Source<'a> + 'a> Table for Adapter<'a, T> {
    type Entry = T::Item;
    const DATA: &'static [Self::Entry] = T::ITEMS;
}
fn main() {}
