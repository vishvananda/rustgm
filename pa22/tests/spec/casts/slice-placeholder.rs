fn slice<T, const N: usize>(data: &[T; N]) -> *const [T] {
    data as *const [_; N] as *const [_]
}
fn main() {}
