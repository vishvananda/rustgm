struct Row(u8);
impl Drop for Row {
    fn drop(&mut self) {}
}
fn slot(row: &mut Row) -> &mut Row {
    row
}
fn check(direct: bool) {
    let mut data = Row(1);
    let source = slot(&mut data);
    let target = if direct { source } else { slot(source) };
    data = Row(0);
    *slot(target) = Row(4);
    let _ = 1 / ((data.0 == 4) as u8);
}
fn main() {
    check(true);
    check(false);
}
