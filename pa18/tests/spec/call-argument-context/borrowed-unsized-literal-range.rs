fn id<T>(x: T) -> T {
    x
}
fn count(values: &[u8]) -> usize {
    match values {
        [_, _] => 2,
        _ => 0,
    }
}
fn main() {
    let _ = count(&id([7, 300]));
}
