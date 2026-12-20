fn sample<T>(values: &[T], stride: usize) -> (&T, &T) {
    let at = |index| &values[stride * index];
    (at(1), at(2))
}
fn main() {
    assert_eq!(sample(&[0, 1, 2, 3, 4], 2), (&2, &4));
}
