#![feature(coroutines, coroutine_trait, stmt_expr_attributes)]

use std::{
    ops::{Coroutine, CoroutineState},
    pin::Pin,
};

struct Inputs {
    nested: (u8, Box<u8>),
    adjustment: u8,
}

fn main() {
    let mut inputs = Inputs {
        nested: (9, Box::new(44)),
        adjustment: 13,
    };
    let mut closure = #[coroutine]
    static move |first: u8| {
        let second = yield inputs.nested.0 ^ first;
        let third = yield inputs.adjustment ^ second;
        first as u32 + (second as u32) * 10 + (third as u32) * 100
    };
    inputs.nested.0 = 100;
    inputs.adjustment = 101;
    let sibling = inputs.nested.1;

    let mut frame = unsafe { Pin::new_unchecked(&mut closure) };
    assert_eq!(frame.as_mut().resume(7), CoroutineState::Yielded(14));
    assert_eq!(frame.as_mut().resume(31), CoroutineState::Yielded(18));
    assert_eq!(frame.as_mut().resume(5), CoroutineState::Complete(817));
    assert_eq!(*sibling, 44);
    println!("coroutine yielded 14 and 18, returned 817, sibling remained 44");
}
