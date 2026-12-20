fn add(left: &u16, right: Option<&u16>) -> u16 {
    let state = right.map_or_else(|| left, |state| state);
    *state
}
fn main() {
    assert_eq!(add(&1, Some(&4)), 4);
    assert_eq!(add(&1, None), 1);
}
