enum Slot<T> {
    Empty,
    Value(T),
}
fn choose<'a>(slot: &Slot<&'a u8>, other: &'a u8) -> u8 {
    match slot {
        Slot::Empty => *other,
        Slot::Value(n) => **n,
    }
}
fn evaluate(value: &u8) -> u8 {
    let slot = Slot::Value(value);
    let use_slot = |other: &u8| choose(&slot, other);
    use_slot(value)
}
fn main() {
    let n = evaluate(&42);
    let _ = 1 / ((n == 42) as u8);
}
