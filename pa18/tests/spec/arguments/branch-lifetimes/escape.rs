enum Read<T, E> {
    Value(T),
    Failed(E),
}
static BASE: u8 = 41;
fn fallback() -> &'static u8 {
    &BASE
}
fn borrowed(value: &u8) -> Read<&u8, bool> {
    Read::Value(value)
}
fn choose(default: bool, value: &u8) -> Read<&'static u8, bool> {
    let result = if default {
        Read::Value(fallback())
    } else {
        borrowed(value)
    };
    result
}
fn read(result: Read<&u8, bool>) -> u8 {
    match result {
        Read::Value(value) => *value,
        Read::Failed(_) => 0,
    }
}
fn main() {
    let value = 42;
    let _ = 1 / ((read(choose(true, &value)) == 41) as u8);
    let _ = 1 / ((read(choose(false, &value)) == 42) as u8);
}
