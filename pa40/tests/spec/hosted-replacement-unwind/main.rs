use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};

struct Item<'a> {
    log: &'a Cell<u64>,
    tag: u64,
    fail: bool,
}

impl Drop for Item<'_> {
    fn drop(&mut self) {
        self.log.set(self.log.get() * 10 + self.tag);
        if self.fail {
            panic_any(37u32);
        }
    }
}

#[inline(never)]
fn replace<'a>(slot: &mut Item<'a>, next: Item<'a>, continued: &Cell<bool>) {
    let _guard = Item {
        log: next.log,
        tag: 3,
        fail: false,
    };
    *slot = next;
    continued.set(true);
}

fn check(fail: bool) {
    let log = Cell::new(0);
    let continued = Cell::new(false);
    let mut slot = Item {
        log: &log,
        tag: 1,
        fail,
    };
    let next = Item {
        log: &log,
        tag: 2,
        fail: false,
    };
    let result = catch_unwind(AssertUnwindSafe(|| replace(&mut slot, next, &continued)));
    if fail {
        assert_eq!(result.unwrap_err().downcast_ref::<u32>(), Some(&37));
    } else {
        assert!(result.is_ok());
    }
    assert_eq!(continued.get(), !fail);
    assert_eq!(slot.tag, 2);
    assert_eq!(log.get(), 13);
    drop(slot);
    assert_eq!(log.get(), 132);
}

#[inline(never)]
fn leave_scope(log: &Cell<u64>, continued: &Cell<bool>, fail: bool) {
    let _outer = Item {
        log,
        tag: 3,
        fail: false,
    };
    {
        let _inner = Item { log, tag: 1, fail };
    }
    continued.set(true);
}

fn check_scope(fail: bool) {
    let log = Cell::new(0);
    let continued = Cell::new(false);
    let result = catch_unwind(AssertUnwindSafe(|| leave_scope(&log, &continued, fail)));
    if fail {
        assert_eq!(result.unwrap_err().downcast_ref::<u32>(), Some(&37));
    } else {
        assert!(result.is_ok());
    }
    assert_eq!(continued.get(), !fail);
    assert_eq!(log.get(), 13);
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    check(false);
    check(true);
    check_scope(false);
    check_scope(true);
}
