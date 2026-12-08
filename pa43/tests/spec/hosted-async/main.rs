#![feature(coroutine_trait)]

use std::{
    future::{Future, IntoFuture},
    ops::{Coroutine, CoroutineState},
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Start(u8);

struct Counter {
    state: u8,
    result: u8,
}

impl IntoFuture for Start {
    type Output = u8;
    type IntoFuture = Counter;

    fn into_future(self) -> Counter {
        Counter {
            state: 0,
            result: self.0,
        }
    }
}

impl Future for Counter {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let counter = unsafe { self.get_unchecked_mut() };
        match counter.state {
            0 => {
                counter.state = 1;
                Poll::Pending
            }
            1 => {
                counter.state = 2;
                Poll::Pending
            }
            _ => Poll::Ready(counter.result),
        }
    }
}

struct SavedPair(u8, u8);

async fn observe(saved: SavedPair) -> (SavedPair, u8) {
    let completed = Start(47).await;
    (saved, completed)
}

async fn immediate(choose: bool) -> SavedPair {
    if choose { SavedPair(20, 30) } else { SavedPair(30, 20) }
}

fn check_immediate(choose: bool) {
    let mut future = immediate(choose);
    let mut context = Context::from_waker(Waker::noop());
    let receiver = unsafe { Pin::new_unchecked(&mut future) };
    match receiver.poll(&mut context) {
        Poll::Ready(SavedPair(first, second)) => println!("immediate {first} {second}"),
        Poll::Pending => panic!("pending without an await"),
    }
}

async fn generic<T: Copy, const N: u8>(capture: T) -> (T, u8) {
    (capture, N)
}

fn generic_block<T: Copy, const N: u8>(capture: T) -> impl Future<Output = (T, T, u8)> {
    async move {
        let copied = capture;
        let ready = Start(N).await;
        (capture, copied, ready)
    }
}

async fn await_generic_block<T: Copy, const N: u8>(capture: T) -> (T, T, u8) {
    (async move {
        let copied = capture;
        let ready = Start(N).await;
        (capture, copied, ready)
    })
    .await
}

fn check_generic_blocks() {
    let mut small = generic_block::<u8, 11>(23);
    let mut wide = await_generic_block::<u32, 13>(513);
    let mut small = unsafe { Pin::new_unchecked(&mut small) };
    let mut wide = unsafe { Pin::new_unchecked(&mut wide) };
    let mut context = Context::from_waker(Waker::noop());
    for _ in 0..2 {
        match (
            small.as_mut().poll(&mut context),
            wide.as_mut().poll(&mut context),
        ) {
            (Poll::Pending, Poll::Pending) => (),
            _ => panic!("generic block completed before its child"),
        }
    }
    match (small.poll(&mut context), wide.poll(&mut context)) {
        (Poll::Ready((a, b, c)), Poll::Ready((d, e, f))) => {
            println!("generic blocks {a} {b} {c} {d} {e} {f}");
        }
        _ => panic!("generic block failed to resume"),
    }
}

fn check_generic() {
    let mut small = generic::<u8, 5>(17);
    let mut wide = generic::<u32, 7>(258);
    let mut context = Context::from_waker(Waker::noop());
    let small = unsafe { Pin::new_unchecked(&mut small) };
    let wide = unsafe { Pin::new_unchecked(&mut wide) };
    match (small.poll(&mut context), wide.poll(&mut context)) {
        (Poll::Ready((a, b)), Poll::Ready((c, d))) => println!("generic {a} {b} {c} {d}"),
        _ => panic!("pending in a generic body without an await"),
    }
}

async fn const_suspension<const N: u8>(value: u8) -> u8 {
    let result = Start(value).await;
    result ^ N
}

fn check_const_suspension<const N: u8>(value: u8) {
    let mut future = const_suspension::<N>(value);
    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    let first = receiver.as_mut().poll(&mut context);
    let second = receiver.as_mut().poll(&mut context);
    let third = receiver.poll(&mut context);
    match (first, second, third) {
        (Poll::Pending, Poll::Pending, Poll::Ready(result)) => println!("const resume {N} {result}"),
        _ => panic!("unexpected const-specialized poll sequence"),
    }
}

async fn type_suspension<T: Copy>(value: T, result: u8) -> (T, u8) {
    let ready = Start(result).await;
    (value, ready)
}

fn check_type_suspension() {
    let mut small = type_suspension(17u8, 47);
    let mut wide = type_suspension(258u32, 83);
    let mut context = Context::from_waker(Waker::noop());
    let mut small = unsafe { Pin::new_unchecked(&mut small) };
    let mut wide = unsafe { Pin::new_unchecked(&mut wide) };
    let mut pending = 0;
    while pending < 2 {
        match (
            small.as_mut().poll(&mut context),
            wide.as_mut().poll(&mut context),
        ) {
            (Poll::Pending, Poll::Pending) => pending += 1,
            _ => panic!("generic future completed early"),
        }
    }
    match (small.poll(&mut context), wide.poll(&mut context)) {
        (Poll::Ready((a, b)), Poll::Ready((c, d))) => println!("type resume {a} {b} {c} {d}"),
        _ => panic!("generic future did not complete"),
    }
}

async fn immediate_child(input: u8) -> u8 {
    input ^ 7
}

async fn await_authored_child(input: u8) -> u8 {
    immediate_child(input).await ^ 5
}

fn check_authored_child() {
    let mut future = await_authored_child(47);
    let mut context = Context::from_waker(Waker::noop());
    let receiver = unsafe { Pin::new_unchecked(&mut future) };
    match receiver.poll(&mut context) {
        Poll::Ready(value) => println!("child ready {value}"),
        Poll::Pending => panic!("capture-only child unexpectedly suspended"),
    }
}

async fn await_suspending_child(input: u8) -> u8 {
    suspending_child(input).await ^ 5
}

async fn suspending_child(input: u8) -> u8 {
    Start(input).await
}

fn check_suspending_child() {
    let mut future = await_suspending_child(47);
    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    let first = receiver.as_mut().poll(&mut context);
    let second = receiver.as_mut().poll(&mut context);
    let third = receiver.poll(&mut context);
    match (first, second, third) {
        (Poll::Pending, Poll::Pending, Poll::Ready(result)) => println!("child resume {result}"),
        _ => panic!("unexpected poll sequence for a suspending child"),
    }
}

struct Manual {
    seen: bool,
}

impl Coroutine<u8> for Manual {
    type Yield = u8;
    type Return = u8;

    fn resume(self: Pin<&mut Self>, input: u8) -> CoroutineState<u8, u8> {
        let state = self.get_mut();
        if state.seen {
            CoroutineState::Complete(input)
        } else {
            state.seen = true;
            CoroutineState::Yielded(input)
        }
    }
}

fn check_manual() {
    let mut manual = Manual { seen: false };
    let mut receiver = unsafe { Pin::new_unchecked(&mut manual) };
    match Coroutine::resume(receiver.as_mut(), 11) {
        CoroutineState::Yielded(value) => println!("manual yielded {value}"),
        CoroutineState::Complete(_) => panic!("manual coroutine completed too early"),
    }
    match Coroutine::resume(receiver, 47) {
        CoroutineState::Complete(value) => println!("manual returned {value}"),
        CoroutineState::Yielded(_) => panic!("manual coroutine yielded twice"),
    }
}

fn check_blocks() {
    let mut original = 83u8;
    let wide = 258u32;
    let mut captured = async move {
        let ready = Start(47).await;
        (original ^ ready, wide)
    };
    original = 4;
    let mut immediate = async { 21u8 };
    let mut context = Context::from_waker(Waker::noop());
    let receiver = unsafe { Pin::new_unchecked(&mut immediate) };
    let immediate = match receiver.poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the capture-free block suspended"),
    };
    let mut receiver = unsafe { Pin::new_unchecked(&mut captured) };
    let first = receiver.as_mut().poll(&mut context);
    let second = receiver.as_mut().poll(&mut context);
    let third = receiver.poll(&mut context);
    match (first, second, third) {
        (Poll::Pending, Poll::Pending, Poll::Ready((word, wide))) => {
            println!("blocks {original} {immediate} {word} {wide}");
        }
        _ => panic!("unexpected async block poll sequence"),
    }
}

fn main() {
    let mut future = observe(SavedPair(83, 9));
    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    match receiver.as_mut().poll(&mut context) {
        Poll::Pending => println!("pending 1"),
        Poll::Ready(_) => panic!("ready in the first poll"),
    }
    match receiver.as_mut().poll(&mut context) {
        Poll::Pending => println!("pending 2"),
        Poll::Ready(_) => panic!("ready in the second poll"),
    }
    match receiver.as_mut().poll(&mut context) {
        Poll::Ready((SavedPair(first, second), result)) => println!("ready {first} {second} {result}"),
        Poll::Pending => panic!("pending in the final poll"),
    }
    check_immediate(true);
    check_immediate(false);
    check_manual();
    check_generic();
    check_generic_blocks();
    check_const_suspension::<5>(47);
    check_const_suspension::<7>(47);
    check_type_suspension();
    check_authored_child();
    check_suspending_child();
    check_blocks();
}
