use std::cell::Cell;
fn same(local: &str) -> bool {
    let fixed: Cell<&'static str> = Cell::new("map");
    (7, Cell::new(local)) == (7, fixed)
}
fn main() {
    let _ = same("map");
}
