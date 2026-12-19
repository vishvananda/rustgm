trait Entry {
    type Value;
}
struct Item;
impl Entry for Item {
    type Value = u8;
}
trait Match<A: Entry> {}
impl Match<Item> for fn(&u8) -> bool {}
impl<A: Entry, F> Match<A> for F where F: FnMut(&A::Value) -> bool {}
fn main() {}
