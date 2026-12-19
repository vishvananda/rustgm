trait Item {
    type First;
}
impl Item for (u8,) {
    type First = u16;
}
impl Item for (u16,) {
    type First = u16;
}

enum Slot<T> {
    Stored(T),
    Empty,
}
fn slot<T>() -> Slot<(T,)> {
    Slot::Empty
}
fn use_slot<I: Item<First = u16>>(_: Slot<I>) {}

fn main() {
    use_slot(slot());
}
