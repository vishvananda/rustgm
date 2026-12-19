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
    // The closure owns `owned`; the accumulator outlives each call, so
    // it cannot hold a borrow of the closure's own capture.
    let owned = [1u8, 2];
    let words = apply(List::new(), move |mut words, _| {
        words.push(&owned[0..1]);
        words
    });
    let _ = words.len;
}
