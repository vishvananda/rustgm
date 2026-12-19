fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
enum Slot<T> { Full(T), Pair { left: T, right: T }, Empty }
type Alias<T> = Slot<T>;
type Bytes = Slot<u8>;
fn total(v: Bytes) -> u8 {
    match v {
        Bytes::Full(x) => x,
        Bytes::Pair { left, right } => left + right,
        Bytes::Empty => 0,
    }
}
fn wide(v: Alias<u16>) -> u16 {
    match v {
        Alias::Full(x) => x,
        Alias::<u16>::Pair { left, right } => left * right,
        Alias::Empty => 1,
    }
}
fn main() {
    check(total(Slot::Full(5)) == 5);
    check(total(Bytes::Pair { left: 2, right: 3 }) == 5);
    check(total(Bytes::Empty) == 0);
    check(wide(Alias::Pair { left: 300, right: 2 }) == 600);
    check(wide(Alias::<u16>::Full(7)) == 7);
    check(wide(Slot::Empty) == 1);
    if let Alias::Full(x) = Bytes::Full(8) { check(x == 8); } else { check(false); }
}
