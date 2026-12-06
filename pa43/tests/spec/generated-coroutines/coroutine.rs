#![feature(coroutines, coroutine_trait, stmt_expr_attributes)]
use std::{
    ops::{Coroutine, CoroutineState},
    pin::Pin,
};

fn main() {
    let mut frame = #[coroutine]
    static |input: u8| {
        let resumed = yield input;
        resumed
    };
    let mut frame = unsafe { Pin::new_unchecked(&mut frame) };
    assert_eq!(frame.as_mut().resume(11), CoroutineState::Yielded(11));
    assert_eq!(frame.as_mut().resume(42), CoroutineState::Complete(42));
}
