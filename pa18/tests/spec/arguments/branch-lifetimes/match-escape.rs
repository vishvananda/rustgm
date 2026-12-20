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
fn choose(key: u8, value: &u8) -> Read<&'static u8, bool> {
    let result = match key {
        0 => Read::Value(fallback()),
        1 => borrowed(value),
        _ => Read::Failed(true),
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
    let _ = 1 / ((read(choose(0, &value)) == 41) as u8);
    let _ = 1 / ((read(choose(1, &value)) == 42) as u8);
    let _ = 1 / ((read(choose(2, &value)) == 0) as u8);
}
