// As in `dying-capture-apply.rs`, but the closure moves a copy of `view`
// into its environment. The copy still borrows `owned`.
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
fn apply<B, F: FnMut(B, u8) -> B>(init: B, mut f: F) -> B {
    f(init, b' ')
}
fn main() {
    let sliced;
    {
        let owned = [b'x', b'y'];
        let view: &[u8] = &owned;
        sliced = apply(List::new(), move |mut words, c| {
            if c == b' ' {
                words.push(view);
            }
            words
        });
    }
    check(sliced.len == 1);
}
