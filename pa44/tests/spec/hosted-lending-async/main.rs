#![cfg_attr(any(explicit_lending, shared_lending), feature(async_fn_traits))]

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Step(bool);

impl Future for Step {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        if this.0 {
            this.0 = false;
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }
}

trait Counter {
    async fn bump(&mut self, amount: u32) -> u32;
}

struct Tally(u32);

impl Counter for Tally {
    async fn bump(&mut self, amount: u32) -> u32 {
        Step(true).await;
        self.0 += amount;
        self.0
    }
}

async fn through_trait(counter: &mut impl Counter, amount: u32) -> u32 {
    counter.bump(amount).await
}

#[cfg(not(any(trait_only, explicit_lending, shared_lending, inferred_lending)))]
async fn invoke(callable: &mut impl AsyncFnMut(u32) -> u32, amount: u32) -> u32 {
    callable(amount).await
}

#[cfg(not(any(trait_only, explicit_lending, shared_lending, inferred_lending)))]
pub fn main() {
    let mut tally = Tally(5);
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut call = async |increment| through_trait(&mut tally, increment).await;
        for (increment, expected) in [(3, 8), (4, 12)] {
            let mut future = std::pin::pin!(invoke(&mut call, increment));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
        }
    }
    assert_eq!(tally.0, 12);
    println!("a lending async closure calls the selected async trait method twice");
}

#[cfg(trait_only)]
pub fn main() {
    let mut tally = Tally(5);
    let mut context = Context::from_waker(Waker::noop());
    for (increment, expected) in [(3, 8), (4, 12)] {
        let mut future = std::pin::pin!(through_trait(&mut tally, increment));
        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
    }
    assert_eq!(tally.0, 12);
    println!("the authored async trait method can suspend with its selected receiver");
}

#[cfg(explicit_lending)]
pub fn main() {
    let mut tally = Tally(5);
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut call = async |increment| through_trait(&mut tally, increment).await;
        for (increment, expected) in [(3, 8), (4, 12)] {
            let mut future = std::pin::pin!(AsyncFnMut::async_call_mut(&mut call, (increment,)));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
        }
    }
    assert_eq!(tally.0, 12);
    println!("the actual lending async call member borrows its closure's capture");
}

#[cfg(shared_lending)]
pub fn main() {
    let tally = Tally(5);
    let mut context = Context::from_waker(Waker::noop());
    let mut call = async |increment: u32| {
        Step(true).await;
        tally.0 + increment
    };
    for (increment, expected) in [(3, 8), (4, 9)] {
        let mut future = std::pin::pin!(AsyncFnMut::async_call_mut(&mut call, (increment,)));
        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
    }
    println!("calling a shared async closure mutably reborrows its receiver");
}

#[cfg(inferred_lending)]
pub fn main() {
    let make = async |value| {
        Step(true).await;
        value
    };
    let mut future = std::pin::pin!(make(11_u32));
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(11));
    println!("the caller's argument determines the deferred async closure input");
}
