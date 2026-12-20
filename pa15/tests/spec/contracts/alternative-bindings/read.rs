enum Value {
    Empty,
    Full(u8),
}
fn pick(left: &Value, right: &Value) -> u8 {
    match (left, right) {
        (Value::Empty, value) | (value, Value::Empty) => match value {
            Value::Empty => 0,
            Value::Full(n) => *n,
        },
        _ => 1,
    }
}
fn main() {
    let n = pick(&Value::Empty, &Value::Full(40)) + pick(&Value::Full(2), &Value::Empty);
    let _ = 1 / ((n == 42) as u8);
}
