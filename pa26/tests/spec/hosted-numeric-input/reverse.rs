fn position<T>(row: &[T], stride: usize) -> usize {
    (|index| index * stride)(3) + row.len()
}
fn main() {
    assert_eq!(position(&[1, 2, 3], 4), 15);
}
