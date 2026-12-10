fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct Guard(u8);
impl Drop for Guard {
    fn drop(&mut self) {
        check(false);
    }
}
enum Value {
    Null,
    Flag(bool),
    Owned(Guard),
}
struct Wrap(Value);
fn default_null() -> &'static Value {
    const DEFAULT: Value = Value::Null;
    &DEFAULT
}
fn direct_flag() -> &'static Value {
    &Value::Flag(true)
}
fn wrapped_null() -> &'static Wrap {
    const WRAP: Wrap = Wrap(Value::Null);
    &WRAP
}
fn array_nulls() -> &'static [Value; 2] {
    const ARR: [Value; 2] = [Value::Null, Value::Flag(false)];
    &ARR
}
fn main() {
    match default_null() {
        Value::Null => {}
        _ => check(false),
    }
    match direct_flag() {
        Value::Flag(v) => check(*v),
        _ => check(false),
    }
    match &wrapped_null().0 {
        Value::Null => {}
        _ => check(false),
    }
    let arr = array_nulls();
    match (&arr[0], &arr[1]) {
        (Value::Null, Value::Flag(v)) => check(!*v),
        _ => check(false),
    }
}
