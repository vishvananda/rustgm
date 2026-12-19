// The inner closure fixes the list element type. The borrow must survive both closures.
enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct List<T> {
    items: [Maybe<T>; 4],
    len: usize,
}
impl<T> List<T> {
    fn new() -> Self {
        List {
            items: [None, None, None, None],
            len: 0,
        }
    }
    fn push(&mut self, value: T) {
        self.items[self.len] = Some(value);
        self.len += 1;
    }
}
fn main() {
    let sliced;
    {
        let owned = [b'x', b'y'];
        let view: &[u8] = &owned;
        let mut words = List::new();
        let mut add = |c: u8| {
            if c == b' ' {
                let mut inner = || words.push(view);
                inner();
            }
        };
        add(b' ');
        sliced = words;
    }
    check(sliced.len == 1);
}
