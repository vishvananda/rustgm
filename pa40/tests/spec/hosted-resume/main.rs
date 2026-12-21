use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any, set_hook};

struct Mark<'a>(&'a Cell<u32>, u32);

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() * 10 + self.1);
    }
}

#[inline(never)]
fn position(index: usize) -> usize {
    if index == 2 {
        panic_any(37u32);
    }
    index
}

#[inline(never)]
fn read<T>(owner: T, bytes: &[u8], index: usize) -> u8 {
    let byte = bytes[position(index)];
    drop(owner);
    byte
}

fn check(trace: &Cell<u32>, index: usize, guarded: bool) {
    trace.set(0);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let _outer = Mark(trace, 1);
        if guarded {
            read(Mark(trace, 2), b"x", index)
        } else {
            read(0u32, b"x", index)
        }
    }));
    match index {
        0 => assert_eq!(result.unwrap(), b'x'),
        1 => assert!(result.is_err()),
        _ => assert_eq!(result.unwrap_err().downcast_ref::<u32>(), Some(&37)),
    }
    assert_eq!(trace.get(), if guarded { 21 } else { 1 });
}

struct Stop;

impl Drop for Stop {
    fn drop(&mut self) {
        panic_any(53u32);
    }
}

#[inline(never)]
fn finish<T>(_earlier: T, _last: Stop) {}

struct Part<'a>(Mark<'a>, bool);

impl Drop for Part<'_> {
    fn drop(&mut self) {
        if self.1 {
            panic_any(self.0.1);
        }
    }
}

fn check_sequence(trace: &Cell<u32>, panic_at: u32) {
    trace.set(0);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let part = |n| Part(Mark(trace, n), n == panic_at);
        drop((part(1), (part(2), part(3)), [part(4), part(5), part(6)]));
    }));
    if panic_at == 0 {
        result.unwrap();
    } else {
        assert_eq!(result.unwrap_err().downcast_ref::<u32>(), Some(&panic_at));
    }
    assert_eq!(trace.get(), 123456);
}

fn main() {
    set_hook(Box::new(|_| {}));
    // A symbol spelling in the program's data must survive object emission.
    let symbol = std::hint::black_box(b"__gxx_personality_v0\0");
    let cell = std::hint::black_box(b"DW.ref.__gxx_personality_v0\0");
    assert_eq!(symbol[0], b'_');
    assert_eq!(cell[7], b'_');
    let trace = Cell::new(0);
    for index in 0..3 {
        check(&trace, index, false);
        check(&trace, index, true);
    }
    for panic_at in 0..=6 {
        check_sequence(&trace, panic_at);
    }
    for guarded in [false, true] {
        trace.set(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _outer = Mark(&trace, 1);
            if guarded {
                finish(Mark(&trace, 2), Stop);
            } else {
                finish(0u32, Stop);
            }
        }));
        assert_eq!(result.unwrap_err().downcast_ref::<u32>(), Some(&53));
        assert_eq!(trace.get(), if guarded { 21 } else { 1 });
    }
}
