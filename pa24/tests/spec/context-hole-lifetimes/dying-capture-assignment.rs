// Storing the first value in a captured Maybe fixes its payload type.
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
fn main() {
    let sliced;
    {
        let owned = [b'x', b'y'];
        let view: &[u8] = &owned;
        let mut last = None;
        let mut add = || {
            last = Some(view);
        };
        add();
        sliced = last;
    }
    check(match sliced {
        Some(_) => true,
        None => false,
    });
}
