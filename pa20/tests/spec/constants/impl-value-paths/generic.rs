#![allow(non_upper_case_globals)]
trait Properties: Sized {
    fn answer() -> Self;
}
struct Byte<T>(T);
impl Byte<u32> {
    const answer: Self = Self(42);
}
impl Properties for Byte<u32> {
    fn answer() -> Self {
        Self::answer
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if <Byte<u32> as Properties>::answer().0 != 42 {
        let _ = fail(0);
    }
}
