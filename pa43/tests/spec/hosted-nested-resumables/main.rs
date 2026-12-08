#![feature(gen_blocks)]

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct AfterOne(bool);

impl Future for AfterOne {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let state = unsafe { self.get_unchecked_mut() };
        if state.0 {
            Poll::Ready(7)
        } else {
            state.0 = true;
            Poll::Pending
        }
    }
}

struct Inputs {
    pair: (u8, u8),
    sibling: Box<u8>,
}

fn nested_async() {
    let mut inputs = Inputs {
        pair: (13, 20),
        sibling: Box::new(61),
    };
    let mut bias = 5u8;
    let mut future = async move {
        let local = 2u8;
        let early = AfterOne(false).await;
        let inner = async move { (inputs.pair.0 ^ AfterOne(false).await) + local + bias };
        (inner.await, inputs.pair.1, early)
    };
    inputs.pair.0 = 100;
    inputs.pair.1 = 101;
    bias = 99;
    let spare = inputs.sibling;

    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    assert_eq!(receiver.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(receiver.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(receiver.poll(&mut context), Poll::Ready((17, 20, 7)));
    assert_eq!((*spare, bias, inputs.pair), (61, 99, (100, 101)));
}

fn nested_generator() {
    let inputs = Inputs {
        pair: (91, 23),
        sibling: Box::new(72),
    };
    let mut outer = gen move {
        let value = {
            let mut child = gen move {
                yield inputs.pair.1;
            };
            match child.next() {
                Some(value) => value,
                None => 0u8,
            }
        };
        yield value;
        yield inputs.pair.0;
    };
    let spare = inputs.sibling;
    assert_eq!(outer.next(), Some(23));
    assert_eq!(outer.next(), Some(91));
    assert_eq!(outer.next(), None);
    assert_eq!(outer.next(), None);
    assert_eq!(*spare, 72);
}

fn main() {
    nested_async();
    nested_generator();
    println!("nested futures resumed and nested generators exhausted with precise owned captures");
}
