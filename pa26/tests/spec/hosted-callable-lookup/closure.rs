trait Read<I, O>: Sized {
    fn take(self) -> u8 {
        1
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {}
fn main() {
    let f = |x: &mut u8| *x;
    assert_eq!(f.take(), 1);
}
