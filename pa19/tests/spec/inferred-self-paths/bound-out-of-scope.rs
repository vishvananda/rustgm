// A parameter's bound does not bring its trait into scope, and an unknown
// Self is not that parameter.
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
fn build<T: m::Make>() -> T {
    <_>::make()
}
fn main() {
    build::<u8>();
}
