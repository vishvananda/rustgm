use std::cell::Cell;

struct Mark<'a>(&'a Cell<u8>, u8);

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() * 10 + self.1);
    }
}

impl Mark<'_> {
    fn absent(&self) -> Option<()> { None }
}

pub fn capture_scope() -> u8 {
    let trace = Cell::new(0);
    let pair = (Mark(&trace, 1), Mark(&trace, 2));
    let moved = move || drop(pair.0);
    moved();
    trace.get()
}

pub fn temporary_scope() -> u8 {
    let trace = Cell::new(0);
    if let Some(()) = Mark(&trace, 1).absent() {
        trace.set(99);
    } else {
        trace.set(trace.get() * 10 + 2);
    }
    trace.get()
}
