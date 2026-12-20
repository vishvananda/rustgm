mod data {
    pub struct Entry {
        pub value: u32,
    }
}
macro_rules! build {
    ($ty:ty, $ctor:path) => {
        fn make() -> $ty {
            $ctor { value: 42 }
        }
    };
}
build!(data::Entry, data::Entry);
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let data::Entry { value } = make();
    if value != 42 {
        let _ = fail(0);
    }
}
