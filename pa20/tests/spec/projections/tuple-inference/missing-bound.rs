trait Width {}
impl Width for u8 {}
impl Width for u16 {}

trait Item {
    type First;
}
impl<T: Width> Item for (T,) {
    type First = T;
}

enum Slot<T> {
    Stored(T),
    Empty,
}
fn slot<T>() -> Slot<(T,)> {
    Slot::Empty
}
fn use_slot<I: Item<First = bool>>(_: Slot<I>) {}

fn main() {
    use_slot(slot());
}
