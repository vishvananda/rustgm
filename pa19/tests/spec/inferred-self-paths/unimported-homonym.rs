// Only traits in scope are candidates. A same-named method of a trait that
// is not imported does not make the path ambiguous.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
mod a {
    pub trait Make {
        fn make() -> Self;
    }
    impl Make for u8 {
        fn make() -> Self {
            7
        }
    }
}
mod b {
    pub trait Build {
        fn make() -> Self;
    }
    impl Build for u16 {
        fn make() -> Self {
            8
        }
    }
}
use a::Make;
fn take(x: u8) -> u8 {
    x
}
fn main() {
    check(take(<_>::make()) == 7);
    check(<u16 as b::Build>::make() == 8);
}
