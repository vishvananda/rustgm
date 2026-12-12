trait Super<T: ?Sized> {
    fn sup(&self) -> u8 {
        1
    }
}
trait Add: Super<Self> {}
impl Super<u8> for u8 {}
impl Add for u8 {}
fn through<T: Add>(value: &T) -> u8 {
    <T as Super<T>>::sup(value)
}
fn main() {
    let _ = through(&1u8);
}
