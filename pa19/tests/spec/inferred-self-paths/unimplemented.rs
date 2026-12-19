// The expected type decides Self, which must then implement the trait.
trait Make {
    fn make() -> Self;
}
impl Make for u8 {
    fn make() -> Self {
        7
    }
}
fn wide(x: u16) -> u16 {
    x
}
fn main() {
    wide(<_>::make());
}
