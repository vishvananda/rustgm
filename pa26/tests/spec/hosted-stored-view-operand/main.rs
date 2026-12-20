fn store() -> impl FnMut(&[u8]) -> u8 {
    let mut seen = Vec::new();
    move |values| {
        seen.push(values.iter());
        *seen[0].next().unwrap()
    }
}
fn main() {
    let mut f = store();
    assert_eq!(f(&[5]), 5);
}
