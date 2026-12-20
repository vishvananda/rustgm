fn shift<T>(_: T, bits: u16) -> (u16, u16) {
    let apply = |n| bits << n;
    let typed = |n| bits << n;
    (apply(3), typed(4u8))
}
fn main() {
    assert_eq!(shift((), 1), (8, 16));
}
