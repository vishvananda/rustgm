trait Number {
    fn read(self) -> u16;
}
impl Number for u16 {
    fn read(self) -> u16 {
        self
    }
}
impl Number for u8 {
    fn read(self) -> u16 {
        self as u16
    }
}
fn sample() -> impl Number {
    31
}
fn main() {
    let _ = 1 / ((sample().read() == 31) as u8);
}
