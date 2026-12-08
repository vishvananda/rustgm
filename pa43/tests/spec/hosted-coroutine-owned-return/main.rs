#![feature(coroutines, coroutine_trait, stmt_expr_attributes)]

use std::{
    ops::{Coroutine, CoroutineState},
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct DropDigit(u32);
impl Drop for DropDigit {
    fn drop(&mut self) {
        let old = TRACE.load(Ordering::Relaxed);
        TRACE.store(old * 10 + self.0, Ordering::Relaxed);
    }
}

fn run(early: bool) {
    TRACE.store(0, Ordering::Relaxed);
    let mut machine = #[coroutine]
    static |initial: bool| {
        let stop = yield DropDigit(initial as u32);
        if stop {
            return DropDigit(5);
        }
        let _local = DropDigit(2);
        DropDigit(3)
    };
    let mut pinned = unsafe { Pin::new_unchecked(&mut machine) };
    let first = match pinned.as_mut().resume(true) {
        CoroutineState::Yielded(value) => value,
        CoroutineState::Complete(_) => panic!("expected an owned yield"),
    };
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    let returned = match pinned.resume(early) {
        CoroutineState::Complete(value) => value,
        CoroutineState::Yielded(_) => panic!("expected an owned return"),
    };
    assert_eq!(TRACE.load(Ordering::Relaxed), if early { 0 } else { 2 });
    drop(machine);
    drop(first);
    drop(returned);
    assert_eq!(TRACE.load(Ordering::Relaxed), if early { 15 } else { 213 });
}

fn main() {
    run(true);
    run(false);
    println!("coroutine transfers each owned return before lexical cleanup");
}
