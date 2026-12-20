trait Source {
    type Item: 'static;
    const ITEMS: &'static [Self::Item];
}
trait Table {
    type Entry: 'static;
    const DATA: &'static [Self::Entry];
}
struct Adapter<T>(T);
impl<T: Source> Table for Adapter<T> {
    type Entry = T::Item;
    const DATA: &'static [Self::Entry] = T::ITEMS;
}
struct Numbers;
impl Source for Numbers {
    type Item = u8;
    const ITEMS: &'static [u8] = &[10, 32];
}
fn main() {
    let x = Adapter::<Numbers>::DATA[1];
    let _ = 1 / ((x == 32) as u8);
}
