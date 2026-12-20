trait Convert<T> {
    fn convert(self) -> T;
}
impl<T> Convert<T> for T {
    fn convert(self) -> T {
        self
    }
}
fn sample() -> impl Convert<u64> {
    21i32
}
fn main() {
    let n = sample().convert();
    let _ = 1 / ((n == 21) as u8);
}
