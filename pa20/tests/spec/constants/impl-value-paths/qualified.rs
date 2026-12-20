#![allow(non_upper_case_globals)]
trait Properties: Sized {
    fn answer() -> Self;
}
struct Byte(u32);
impl Byte {
    const answer: Self = Self(42);
}
impl Properties for Byte {
    fn answer() -> Self {
        let f: fn() -> Self = <Self as Properties>::answer;
        Self::answer
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if <Byte as Properties>::answer().0 != 42 {
        let _ = fail(0);
    }
}
