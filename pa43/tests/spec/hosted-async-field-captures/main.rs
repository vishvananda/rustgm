use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct ReadyAfterOne(bool);

impl Future for ReadyAfterOne {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let gate = unsafe { self.get_unchecked_mut() };
        if gate.0 {
            Poll::Ready(7)
        } else {
            gate.0 = true;
            Poll::Pending
        }
    }
}

struct Inputs {
    nested: (u8, Box<u8>),
    weight: u32,
}

fn main() {
    let mut inputs = Inputs {
        nested: (12, Box::new(61)),
        weight: 23,
    };
    let mut future = async move {
        let ready = ReadyAfterOne(false).await;
        (inputs.nested.0 ^ ready, inputs.weight)
    };
    inputs.nested.0 = 100;
    inputs.weight = 101;
    let sibling = inputs.nested.1;

    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    assert_eq!(receiver.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(receiver.poll(&mut context), Poll::Ready((11, 23)));
    assert_eq!(*sibling, 61);
    println!("async block returned 11 and 23; sibling remained 61");
}
