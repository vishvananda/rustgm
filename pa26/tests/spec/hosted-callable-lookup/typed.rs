trait Read<I, O>: Sized {
    fn take(self) -> u8 {
        1
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {}
fn start(i: usize) -> usize {
    let mut open: Option<usize> = None;
    if let Some(value) = open.take() {
        return value;
    }
    open = Some(i);
    open.take().unwrap()
}
fn main() {
    assert_eq!(start(7), 7);
}
