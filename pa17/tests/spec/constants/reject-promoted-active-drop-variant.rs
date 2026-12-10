struct Guard(u8);
impl Drop for Guard {
    fn drop(&mut self) {}
}
enum Value {
    Null,
    Owned(Guard),
}
fn active_owned() -> &'static Value {
    const ACTIVE: Value = Value::Owned(Guard(1));
    &ACTIVE
}
fn main() {
    let _ = active_owned();
}
