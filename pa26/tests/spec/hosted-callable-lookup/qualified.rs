trait Read<I, O>: Sized {
    fn take(self) -> u8 {
        1
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {}
fn start(i: usize) -> usize {
    let mut open = None;
    if let Some(value) = Option::take(&mut open) {
        return value;
    }
    open = Some(i);
    Option::take(&mut open).unwrap()
}
fn main() {
    assert_eq!(start(7), 7);
}
