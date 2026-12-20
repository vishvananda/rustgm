struct Cell {
    value: u32,
}
macro_rules! build {
    ($ty:ty, $ctor:expr) => {
        fn make() -> $ty {
            $ctor { value: 42 }
        }
    };
}
build!(Cell, Cell);
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let Cell { value } = make();
    if value != 42 {
        let _ = fail(0);
    }
}
