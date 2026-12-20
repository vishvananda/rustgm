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
        .chain([0u32])
}
fn main() {}
