#[cfg(rustc_oracle)]
use std::{
    future::{Future, IntoFuture},
    pin::Pin,
    task::{Context, Poll},
};

#[cfg(not(rustc_oracle))]
pub trait IntoFuture {
    type Output;
    type IntoFuture: Future<Output = Self::Output>;

    #[lang = "into_future"]
    fn into_future(self) -> Self::IntoFuture;
}

#[cfg(not(rustc_oracle))]
impl<F: Future> IntoFuture for F {
    type Output = F::Output;
    type IntoFuture = F;

    fn into_future(self) -> F {
        self
    }
}

struct Start(u32);

struct Child {
    state: u8,
    result: u32,
}

impl IntoFuture for Start {
    type Output = u32;
    type IntoFuture = Child;

    fn into_future(self) -> Child {
        Child {
            state: 0,
            result: self.0,
        }
    }
}

impl Future for Child {
    type Output = u32;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u32> {
        #[cfg(rustc_oracle)]
        let child = self.get_mut();
        #[cfg(not(rustc_oracle))]
        let child = self.pointer;
        match child.state {
            0 => {
                child.state = 1;
                Poll::Pending
            }
            _ => Poll::Ready(child.result),
        }
    }
}

pub async fn suspends(value: u32) -> u32 {
    Start(value).await
}

pub async fn suspends_twice<T: Copy>(saved: T, left: u32, right: u32) -> (T, u32, u32) {
    let kept = saved;
    let first_result = Start(left).await;
    let second_result = Start(right).await;
    (kept, first_result, second_result)
}

pub async fn suspends_in_block(value: u32) -> u32 {
    let first = async move { Start(value).await }.await;
    async move { first }.await
}

pub fn generic_block<T: Copy, const N: u32>(saved: T) -> impl Future<Output = (T, T, u32)> {
    async move {
        let kept = saved;
        let result = Start(N).await;
        (saved, kept, result)
    }
}

struct Part(u32);

struct Pair {
    first: Part,
    second: Part,
}

fn take(Part(value): Part) -> u32 {
    value
}

pub async fn partial_pair(first: u32, second: u32) -> (u32, u32, u32) {
    let pair = Pair {
        first: Part(first),
        second: Part(second),
    };
    let saved = take(pair.first);
    let child = Start(71).await;
    (saved, take(pair.second), child)
}
