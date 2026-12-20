fn read<'a>(values: &'a [u8]) -> impl FnMut() -> Option<&'a u8> {
    let mut seen = Vec::new();
    move || {
        let data = [values[0], 7];
        seen.push(data.iter());
        seen.pop()?.next()
    }
}
fn main() {
    let data = [3, 7];
    let mut f = read(&data);
    assert_eq!(f(), Some(&3));
    assert_eq!(f(), Some(&3));
}
