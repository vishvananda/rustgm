// Replacing the accumulator fixes its payload type without a method call.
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
fn apply<B, F: FnMut(B, u8) -> B>(init: B, mut f: F) -> B {
    f(init, b' ')
}
fn main() {
    let sliced;
    {
        let owned = [b'x', b'y'];
        let view: &[u8] = &owned;
        sliced = apply(None, |mut last, c| {
            if c == b' ' {
                last = Some(view);
            }
            last
        });
    }
    check(match sliced {
        Some(_) => true,
        None => false,
    });
}
