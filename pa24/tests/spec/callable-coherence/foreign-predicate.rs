fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Pred {
    fn test(&mut self, input: u8) -> bool;
}
impl Pred for u8 {
    fn test(&mut self, input: u8) -> bool {
        *self == input
    }
}
// `u8` is not callable, and the call traits stand for core's `#[fundamental]`
// traits: no crate can add an implementation for it later.
impl<F: FnMut(u8) -> bool> Pred for F {
    fn test(&mut self, input: u8) -> bool {
        self(input)
    }
}
fn main() {
    let mut seven = 7u8;
    check(seven.test(7));
    check(!seven.test(8));
    let mut small = |input: u8| input < 3;
    check(small.test(2));
    check(!small.test(3));
}
