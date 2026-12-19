// The closure has no contextual signature. It captures the list `words`,
// whose element type is still open, and fills it with the captured `view`.
// The creator reads `words` with that element type, a borrow of `owned`,
// and `owned` outlives every use of it.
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
    let owned = [b'x', b'y'];
    let view: &[u8] = &owned;
    let sliced;
    {
        let mut words = List::new();
        let mut add = |c: u8| {
            if c == b' ' {
                words.push(view);
            }
        };
        add(b' ');
        add(b' ');
        sliced = words;
    }
    let first = match sliced.items[0] {
        Some(slice) => slice[0],
        None => 0,
    };
    check(sliced.len == 2 && first == b'x');
}
