// Both sources must outlive the stored slice, even when one outlives the other.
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
    let outer = [b'z'];
    let longer: &[u8] = &outer;
    let sliced;
    {
        let owned = [b'x', b'y'];
        let view: &[u8] = &owned;
        let mut last = None;
        let mut add = |c: u8| {
            if c == b' ' {
                last = Some(view);
            } else {
                last = Some(longer);
            }
        };
        add(b' ');
        sliced = last;
    }
    check(match sliced {
        Some(_) => true,
        None => false,
    });
}
