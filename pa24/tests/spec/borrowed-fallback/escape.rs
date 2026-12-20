enum Slot<T> {
    Empty,
    Value(T),
}
fn read(slot: &Slot<&'static u8>) -> u8 {
    match slot {
        Slot::Empty => 42,
        Slot::Value(n) => **n,
    }
}
fn evaluate(value: &u8) -> u8 {
    let slot = Slot::Value(value);
    let use_slot = || read(&slot);
    use_slot()
}
fn main() {
    let n = evaluate(&42);
    let _ = 1 / ((n == 42) as u8);
}
