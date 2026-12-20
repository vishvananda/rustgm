const BASE: u16 = 7;
fn total(on: bool) -> u16 {
    let mut sum = 0u16;
    for tag in [BASE]
        .into_iter()
        .chain(on.then_some([0u32, 1]).into_iter().flatten())
    {
        sum += tag;
    }
    sum
}
fn main() {
    assert_eq!(total(false), 7);
    assert_eq!(total(true), 8);
}
