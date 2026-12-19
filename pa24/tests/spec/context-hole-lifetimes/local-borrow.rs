enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};
struct List<T> {
    items: [Maybe<T>; 4],
    len: usize,
}
impl<T> List<T> {
    fn new() -> Self {
        List { items: [None, None, None, None], len: 0 }
    }
    fn push(&mut self, value: T) {
        self.items[self.len] = Some(value);
        self.len += 1;
    }
}
fn apply<B, F: FnMut(B, u8) -> B>(init: B, mut f: F) -> B {
    f(init, b' ')
}
fn main() {
    // The accumulator outlives each call, so it cannot hold a borrow of
    // the body's own local.
    let words = apply(List::new(), |mut words, c| {
        let local = [c, c];
        words.push(&local[0..1]);
        words
    });
    let _ = words.len;
}
