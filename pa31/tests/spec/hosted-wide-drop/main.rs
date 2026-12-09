use std::{cell::Cell, mem::ManuallyDrop, ptr};

struct Entry<'a> {
    trace: &'a Cell<u32>,
    digit: u32,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        self.trace.set(self.trace.get() * 10 + self.digit);
    }
}

trait Erased {
    fn digit(&self) -> u32;
}

impl Erased for Entry<'_> {
    fn digit(&self) -> u32 {
        self.digit
    }
}

fn main() {
    let trace = Cell::new(0);
    let digit = std::hint::black_box(3);
    let mut placed = ManuallyDrop::new(Entry {
        trace: &trace,
        digit,
    });
    let data: *mut dyn Erased = &mut *placed;
    unsafe { ptr::drop_in_place(data) };
    let placed_trace = trace.get();

    let owned: Box<dyn Erased + '_> = Box::new(Entry {
        trace: &trace,
        digit: 5,
    });
    let virtual_digit = owned.digit();
    drop(owned);
    let object_trace = trace.get();

    let sequence: Box<[_]> = Box::new([
        Entry {
            trace: &trace,
            digit: 7,
        },
        Entry {
            trace: &trace,
            digit: 9,
        },
    ]);
    drop(sequence);
    println!(
        "{placed_trace} {virtual_digit} {object_trace} {}",
        trace.get()
    );
}
