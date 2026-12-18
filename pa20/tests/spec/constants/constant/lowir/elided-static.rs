// An associated constant's type can elide a reference lifetime when no
// lifetime is in scope at its owner. As in a free constant, the elided
// lifetime is 'static: each value below is returned as a 'static reference.
struct Counters;
impl Counters {
    const DELTAS: &[(u8, i16)] = &[(0, 1), (1, -1)];
    const FIRST: &'_ u8 = &7;
    const NESTED: &&u8 = &&3;
}
struct Wrap<T>(T);
impl<T> Wrap<T> {
    const UNIT: &u8 = &2;
}
trait Table {
    const ROWS: &[u8];
    const ID: &'static u8;
}
struct Small;
impl Table for Small {
    const ROWS: &[u8] = &[4, 5];
    const ID: &u8 = &9;
}
fn rows<T: Table>() -> &'static [u8] {
    T::ROWS
}
fn id<T: Table>() -> &'static u8 {
    T::ID
}
fn deltas() -> &'static [(u8, i16)] {
    Counters::DELTAS
}
fn first() -> &'static u8 {
    Counters::FIRST
}
fn nested() -> &'static &'static u8 {
    Counters::NESTED
}
fn unit() -> &'static u8 {
    Wrap::<u16>::UNIT
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let shifted = match deltas() {
        [(0, up), (1, down)] => *up - *down,
        _ => 0,
    };
    check(shifted == 2);
    let total = match rows::<Small>() {
        [a, b] => *a + *b,
        _ => 0,
    };
    check(total == 9);
    check(*id::<Small>() == 9);
    check(*first() + **nested() + *unit() == 12);
}
