trait Entry {
    type Value;
}
struct Item;
impl Entry for Item {
    type Value = u8;
}
struct Ignore;
trait Match<A: Entry, B: Entry> {
    fn accepts(&mut self, a: &A::Value, b: &B::Value) -> bool;
}
impl<A: Entry, B: Entry> Match<A, B> for Ignore {
    fn accepts(&mut self, _: &A::Value, _: &B::Value) -> bool {
        true
    }
}
impl<A: Entry, B: Entry, F> Match<A, B> for F
where
    F: FnMut(&A::Value, &B::Value) -> bool,
{
    fn accepts(&mut self, a: &A::Value, b: &B::Value) -> bool {
        self(a, b)
    }
}
fn compare<M: Match<Item, Item>>(mut m: M) -> bool {
    m.accepts(&2, &3)
}
fn main() {
    let _ = 1 / ((compare(Ignore) && !compare(|x: &u8, y: &u8| x == y)) as u32);
}
