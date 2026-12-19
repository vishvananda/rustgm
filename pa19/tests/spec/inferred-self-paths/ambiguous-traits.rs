// Two traits in scope declare `make`. Self is unknown, so neither can be
// ruled out, and the expected type cannot choose between different methods.
trait Make {
    fn make() -> Self;
}
trait Build {
    fn make() -> Self;
}
impl Make for u8 {
    fn make() -> Self {
        7
    }
}
impl Build for u16 {
    fn make() -> Self {
        8
    }
}
fn take(x: u8) -> u8 {
    x
}
fn main() {
    take(<_>::make());
}
