use std::cell::Cell;
fn require<T: Send>(_: T) {}
fn main() {
    let value = Cell::new(42u32);
    require(async { value.get() });
}
