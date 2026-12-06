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
    check_aggregate();
    check_immediate_aggregate();
}

struct Pair(u8, u32);

struct Packet {
    pair: Pair,
    sibling: Box<u8>,
}

fn consume(pair: Pair, delta: u8) -> (u8, u32) {
    (pair.0 + delta, pair.1)
}

fn check_aggregate() {
    let packet = Packet {
        pair: Pair(19, 520),
        sibling: Box::new(73),
    };
    let mut future = async move {
        let delta = ReadyAfterOne(false).await;
        consume(packet.pair, delta)
    };
    let sibling = packet.sibling;
    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    assert_eq!(receiver.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(receiver.poll(&mut context), Poll::Ready((26, 520)));
    assert_eq!(*sibling, 73);
    println!("async block consumed the saved pair 26 and 520");
}

fn check_immediate_aggregate() {
    let packet = Packet {
        pair: Pair(39, 901),
        sibling: Box::new(83),
    };
    let mut future = async move { consume(packet.pair, 4) };
    let sibling = packet.sibling;
    let mut context = Context::from_waker(Waker::noop());
    let receiver = unsafe { Pin::new_unchecked(&mut future) };
    assert_eq!(receiver.poll(&mut context), Poll::Ready((43, 901)));
    assert_eq!(*sibling, 83);
    println!("async block consumed the ready pair 43 and 901");
}
