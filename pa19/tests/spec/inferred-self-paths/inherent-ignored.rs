// An unknown Self has no inherent methods to consult: `<_>::make()` is the
// trait's `make`, although the type it settles on has an inherent one.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Make {
    fn make() -> Self;
}
struct S(u8);
impl S {
    #[allow(dead_code)]
    fn make() -> Self {
        S(1)
    }
}
impl Make for S {
    fn make() -> Self {
        S(2)
    }
}
fn take(s: S) -> u8 {
    s.0
}
fn main() {
    check(take(<_>::make()) == 2);
}
