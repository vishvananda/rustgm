struct Slot<T>(Option<T>);
fn empty<T>() -> u8 { const { let slot: Slot<T> = Slot(None); 3 } }
fn main() { let n = empty::<u8>(); }
