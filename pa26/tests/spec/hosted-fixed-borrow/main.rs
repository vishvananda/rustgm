trait Group: Sized {
    fn children(&self) -> Option<&[Self]>;
}
struct Row(Vec<Row>);
impl Group for Row {
    fn children(&self) -> Option<&[Self]> {
        Some(&self.0)
    }
}
fn fixed<'a, T: Group, const N: usize>(group: &'a T) -> Result<&'a [T; N], ()> {
    group
        .children()
        .and_then(|entries| entries.try_into().ok())
        .ok_or(())
}
#[cfg(escape)]
fn leak(group: &Row) -> Result<&'static [Row; 2], ()> {
    group
        .children()
        .and_then(|entries| entries.try_into().ok())
        .ok_or(())
}
fn main() {
    let group = Row(vec![Row(vec![]), Row(vec![])]);
    let pair: &[Row; 2] = fixed(&group).unwrap();
    assert!(pair[1].0.is_empty());
    assert!(fixed::<Row, 3>(&group).is_err());
}
