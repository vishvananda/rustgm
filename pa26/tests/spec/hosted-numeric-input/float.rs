fn scale<T>(_: T, factor: f32) -> f32 {
    let scale = |n| factor * n;
    scale(1.5)
}
fn main() {
    assert_eq!(scale((), 4.0), 6.0);
}
