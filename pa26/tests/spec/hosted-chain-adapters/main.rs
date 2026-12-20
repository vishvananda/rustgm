fn part(x: &[u16]) -> impl Iterator<Item = u16> + '_ {
    x.iter().copied()
}
fn collect<'a>(values: &'a [u16]) -> impl Iterator<Item = u16> + 'a {
    values
        .iter()
        .filter_map(|x| Some(*x))
        .chain(part(values).flat_map(|x| [x]))
        .chain(values.iter().filter_map(|x| Some(*x)))
        .chain(part(values).chain(values.iter().copied().take(0)))
        .chain(part(values).flat_map(|x| [x]))
        .chain(values.iter().filter_map(|x| Some(*x)))
        .chain(part(values).chain(values.iter().copied().take(0)))
        .chain(part(values).flat_map(|x| [x]))
        .chain(values.iter().filter_map(|x| Some(*x)))
        .chain(part(values).chain(values.iter().copied().take(0)))
        .chain(part(values).flat_map(|x| [x]))
        .chain(values.iter().filter_map(|x| Some(*x)))
        .chain(part(values).chain(values.iter().copied().take(0)))
}
fn main() {
    let data = [1u16, 2];
    let result = collect(&data).count();
    assert_eq!(result, 26);
}
