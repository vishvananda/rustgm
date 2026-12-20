struct Cell {
    value: u32,
}
macro_rules! build {
    ($ctor:path) => {
        $ctor { value: 42 }
    };
}
fn make() -> Cell {
    build!(Cell)
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let Cell { value } = make();
    if value != 42 {
        let _ = fail(0);
    }
}
