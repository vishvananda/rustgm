#[derive(Debug, PartialEq)]
enum Kind<R = u8, T = u16> {
    A,
    B,
    Seen(R, T),
}
struct State<R = u8, T = u16> {
    kind: Kind<R, T>,
}
fn observe(a: bool, b: bool) -> Vec<State> {
    let mut map = std::collections::BTreeMap::<u8, Vec<State>>::new();
    for kind in [a.then_some(Kind::<u32, u16>::A), b.then_some(Kind::B)]
        .into_iter()
        .flatten()
    {
        map.entry(1).or_default().push(State { kind });
    }
    map.remove(&1).unwrap_or_default()
}
fn main() {
    let rows = observe(true, true);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].kind, Kind::B);
    assert_eq!(observe(false, false).len(), 0);
}
