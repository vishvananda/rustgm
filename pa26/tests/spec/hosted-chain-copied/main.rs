fn collect<'a>(values: &'a [u16]) -> impl Iterator<Item = u16> + 'a {
    values
        .iter()
        .copied()
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
        .chain(values.iter().copied())
}
fn main() {
    let data = [1u16, 2];
    let result = collect(&data).count();
    assert_eq!(result, 26);
}
