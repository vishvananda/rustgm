#![feature(coroutines, coroutine_trait, stmt_expr_attributes)]

use std::{
    ops::{Coroutine, CoroutineState},
    pin::Pin,
    sync::atomic::{AtomicU8, Ordering},
};

static EFFECTS: AtomicU8 = AtomicU8::new(0);

fn observe(value: u8) -> u8 {
    EFFECTS.fetch_add(1, Ordering::Relaxed);
    value
}

fn main() {
    let mut closure = #[coroutine]
    static |first: u8| {
        let second = yield observe(first);
        let third = yield observe(first ^ second);
        first as u32 + (second as u32) * 10 + (third as u32) * 100
    };
    assert_eq!(EFFECTS.load(Ordering::Relaxed), 0);
    let mut frame = unsafe { Pin::new_unchecked(&mut closure) };
    assert_eq!(frame.as_mut().resume(11), CoroutineState::Yielded(11));
    assert_eq!(frame.as_mut().resume(42), CoroutineState::Yielded(33));
    assert_eq!(frame.as_mut().resume(7), CoroutineState::Complete(1131));
    assert_eq!(EFFECTS.load(Ordering::Relaxed), 2);
    println!("yielded 11 33, returned 1131, effects 2");
}
