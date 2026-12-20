struct Generic<T> {
    value: T,
}
macro_rules! build {
    ($ty:ty, $ctor:path) => {
        fn make() -> $ty {
            $ctor { value: 42 }
        }
    };
}
build!(Generic<u32>, Generic<u32>);
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let Generic { value } = make();
    if value != 42 {
        let _ = fail(0);
    }
}
