trait Convert<T> {
    fn convert(self) -> T;
}
impl<T> Convert<T> for T {
    fn convert(self) -> T {
        self
    }
}
fn sample() -> impl Convert<f32> {
    21.5
}
fn main() {
    let n = sample().convert();
    let _ = 1 / ((n == 21.5) as u8);
}
