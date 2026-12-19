// The trait declaring `make` is not in scope, so `<_>::make` names nothing.
mod m {
    pub trait Make {
        fn make() -> Self;
    }
    impl Make for u8 {
        fn make() -> Self {
            7
        }
    }
}
fn take(x: u8) -> u8 {
    x
}
fn main() {
    take(<_>::make());
}
