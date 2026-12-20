const BASE: u16 = 7;
fn total(on: bool) -> u16 {
    [BASE]
        .into_iter()
        .chain(on.then_some([0, 1]).into_iter().flatten())
        .sum()
}
fn main() {
    assert_eq!(total(false), 7);
    assert_eq!(total(true), 8);
}
