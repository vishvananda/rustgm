const BASE: u16 = 7;
fn total(on: bool) -> u16 {
    let mut set = std::collections::BTreeSet::from([0u16, 1, 7]);
    for tag in [BASE]
        .into_iter()
        .chain(on.then_some([0, 1]).into_iter().flatten())
    {
        set.remove(&tag);
    }
    set.len() as u16
}
fn main() {
    assert_eq!(total(false), 2);
    assert_eq!(total(true), 0);
}
