use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any, set_hook};

type Block = [u8; 16384];

struct Mark<'a>(&'a Cell<u32>, u32, Block);

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        assert_eq!(self.2[77], self.1 as u8);
        self.0.set(10 * self.0.get() + self.1);
    }
}

fn mark(trace: &Cell<u32>, id: u8) -> Mark<'_> {
    Mark(trace, id.into(), [id; 16384])
}

fn last(trace: &Cell<u32>, fail: bool) -> Mark<'_> {
    if fail {
        panic_any(17u32);
    }
    mark(trace, 4)
}

fn assemble(trace: &Cell<u32>, fail: bool) {
    let input = mark(trace, 1);
    let saved = &input.2;
    let _first = mark(trace, 2);
    let part = (mark(trace, 3), last(trace, fail));
    assert_eq!(saved[77], 1);
    let three = part.0;
    drop(part.1);
    drop(three);
    assert_eq!(saved[77], 1);
}

fn main() {
    set_hook(Box::new(|_| {}));
    let trace = Cell::new(0);
    assemble(&trace, false);
    assert_eq!(trace.get(), 4321);
    trace.set(0);
    let result = catch_unwind(AssertUnwindSafe(|| assemble(&trace, true)));
    assert!(result.is_err());
    assert_eq!(trace.get(), 321);
}
