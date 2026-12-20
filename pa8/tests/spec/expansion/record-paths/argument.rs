struct Cell {
    value: u32,
}
fn pass(x: Cell) -> Cell {
    x
}
macro_rules! build {
    ($ty:ty, $ctor:path) => {
        fn make() -> $ty {
            pass($ctor { value: 42 })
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
