#![allow(non_upper_case_globals)]
trait Properties: Sized {
    fn make() -> Self;
    fn answer() -> Self;
}
struct Byte(u32);
impl Byte {
    const answer: Self = Self(42);
}
impl Properties for Byte {
    fn make() -> Self {
        Self::answer
    }
    fn answer() -> Self {
        Byte(0)
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if <Byte as Properties>::make().0 != 42 {
        let _ = fail(0);
    }
}
