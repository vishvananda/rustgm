fn collect<'a>(values: &'a [u16]) -> impl Iterator<Item = &'static u16> + 'a {
    values
        .iter()
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
        .chain(values.iter())
}
fn main() {}
