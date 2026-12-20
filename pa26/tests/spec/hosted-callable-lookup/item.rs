trait Read<I, O>: Sized {
    fn take(self) -> u8 {
        1
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {}
fn factory(x: &mut u8) -> u8 {
    *x
}
fn main() {
    assert_eq!(factory.take(), 1);
}
