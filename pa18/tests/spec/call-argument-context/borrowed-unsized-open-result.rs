fn make<T>() -> T {
    loop {}
}
fn count(values: &[u8]) -> usize {
    match values {
        [_, _] => 2,
        _ => 0,
    }
}
fn main() {
    let _ = count(&make());
}
