enum Value {
    Empty,
    Full(u8),
}
fn pick<'a, 'b: 'a>(left: &'a Value, right: &'b Value) -> &'a Value {
    match (left, right) {
        (Value::Empty, value) | (value, Value::Empty) => value,
        _ => left,
    }
}
fn main() {
    let n = match pick(&Value::Empty, &Value::Full(42)) {
        Value::Empty => 0,
        Value::Full(n) => *n,
    };
    let _ = 1 / ((n == 42) as u8);
}
