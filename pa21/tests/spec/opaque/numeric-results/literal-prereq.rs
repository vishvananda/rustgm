trait Number<U> {
    fn read(self) -> U;
}
trait Input {}
impl Input for u16 {}
impl<T: Input> Number<T> for T {
    fn read(self) -> T {
        self
    }
}
fn sample() -> impl Number<u16> {
    17
}
fn main() {
    let _ = 1 / ((sample().read() == 17) as u8);
}
