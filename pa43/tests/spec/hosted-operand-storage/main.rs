#![feature(gen_blocks)]

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Pair(u16, u16);

fn sample(input: *const u16) -> Pair {
    let first = unsafe { *input };
    Pair(first, first + 1)
}

fn score(pair: Pair, extra: u16) -> u32 {
    u32::from(pair.0) * 100 + u32::from(pair.1) + u32::from(extra)
}

fn generator(input: *const u16, selected: fn(Pair, u16) -> u32) -> impl Iterator<Item = u32> {
    gen move {
        let tally = selected(sample(input), {
            yield 11;
            7
        });
        let group = (sample(input), {
            yield tally;
            unsafe { *input }
        });
        let mut cells = [Pair(0, 0), Pair(0, 0)];
        cells[{
            yield 22;
            1
        }] = sample(input);
        let [_, replacement] = cells;
        yield score(group.0, group.1);
        yield score(replacement, 0);
    }
}

fn check_generator() {
    let mut input = 10_u16;
    let pointer = &raw mut input;
    let mut iterator = generator(pointer, score);
    assert_eq!(iterator.next(), Some(11));
    unsafe { *pointer = 20 };
    assert_eq!(iterator.next(), Some(1018));
    unsafe { *pointer = 30 };
    assert_eq!(iterator.next(), Some(22));
    // The computed assignment place is evaluated after its right operand.
    unsafe { *pointer = 40 };
    let mut moved = iterator;
    assert_eq!(moved.next(), Some(2051));
    assert_eq!(moved.next(), Some(3031));
    assert_eq!(moved.next(), None);
    assert_eq!(moved.next(), None);
}

struct Pause(bool);

impl Future for Pause {
    type Output = u16;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u16> {
        if self.0 {
            Poll::Ready(3)
        } else {
            self.0 = true;
            Poll::Pending
        }
    }
}

struct Reading {
    pair: Pair,
    observed: u16,
}

async fn async_operands(input: *const u16, selected: fn(Pair, u16) -> u32) -> (u32, u32) {
    let result = selected(sample(input), Pause(false).await);
    let fields = Reading {
        pair: sample(input),
        observed: Pause(false).await,
    };
    (result, score(fields.pair, fields.observed))
}

fn check_async() {
    let mut input = 50_u16;
    let pointer = &raw mut input;
    let mut pending = async_operands(pointer, score);
    let mut receiver = unsafe { Pin::new_unchecked(&mut pending) };
    let mut context = Context::from_waker(Waker::noop());
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *pointer = 60 };
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *pointer = 70 };
    assert_eq!(receiver.poll(&mut context), Poll::Ready((5054, 6064)));
}

fn main() {
    check_generator();
    check_async();
    println!("aggregate operands and indirect calls retained their source order");
}
