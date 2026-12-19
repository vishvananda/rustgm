fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct Table {
    apply: fn(u32) -> u32,
    pair: (fn(u32) -> u32, u8),
}
fn add<const N: u32>(value: u32) -> u32 {
    value + N
}
fn keep<T>(value: u32) -> u32 {
    value
}
fn table<const N: u32>() -> &'static Table {
    &Table { apply: add::<N>, pair: (add::<3>, 1) }
}
fn typed<T>() -> &'static fn(u32) -> u32 {
    &(keep::<T> as fn(u32) -> u32)
}
fn main() {
    check((table::<5>().apply)(1) == 6);
    check((table::<20>().apply)(1) == 21);
    check((table::<7>().pair.0)(1) == 4);
    check(typed::<u8>()(9) == 9);
    check(typed::<(u16, bool)>()(11) == 11);
}
