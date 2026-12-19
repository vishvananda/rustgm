enum Slot<T> { Full(T), Empty }
type Bytes = Slot<u8>;
fn main() {
    let v: Bytes = Slot::Empty;
    match v {
        Bytes::Missing(_) => {}
        _ => {}
    }
}
