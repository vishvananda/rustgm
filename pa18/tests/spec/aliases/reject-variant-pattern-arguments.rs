enum Slot<T> { Full(T), Empty }
type Alias<T> = Slot<T>;
fn main() {
    let v: Slot<u8> = Slot::Empty;
    match v {
        Alias::Full::<u8>(_) => {}
        Alias::Empty => {}
    }
}
