use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
#[repr(C)]
struct Chunk(u64, u64, u64);
struct Keep<'a>(&'a Cell<u64>, Chunk);
impl Drop for Keep<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + self.1.2);
    }
}
#[inline(never)]
fn make(x: u64) -> Chunk {
    if x == 0 {
        panic!("missing chunk")
    }
    Chunk(x, x + 1, x + 2)
}
#[inline(never)]
fn new_keep(cell: &Cell<u64>) -> Keep<'_> {
    Keep(cell, make(4))
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let value = Cell::new(0);
    let mut old = make(9);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _incomplete = (new_keep(&value), make(5), make(0));
        old = make(1);
    }));
    assert!(outcome.is_err());
    assert_eq!(value.get(), 6);
    let again = catch_unwind(AssertUnwindSafe(|| old = make(0)));
    assert!(again.is_err());
    assert_eq!(old.2, 11);
    println!("{} {}", value.get(), old.2);
}
