trait Read<I, O>: Sized {
    fn take(self) -> u8 {
        1
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {}
enum State<T> {
    Some(T),
    None,
}
impl<T> State<T> {
    fn take(&mut self) -> State<T> {
        State::None
    }
}
fn start(i: usize) -> usize {
    let mut open = State::None;
    if let State::Some(value) = open.take() {
        return value;
    }
    open = State::Some(i);
    if let State::Some(value) = open {
        return value;
    }
    0
}
fn main() {
    let _ = 1 / ((start(7) == 7) as u8);
}
