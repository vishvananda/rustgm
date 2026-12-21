use std::future::Future;
use std::task::{Context, Poll, Waker};

async fn apply(f: &mut impl AsyncFnMut(u32) -> u32, n: u32) -> u32 {
    f(n).await
}

fn main() {
    let mut total = 5u32;
    let mut context = Context::from_waker(Waker::noop());
    let mut add = async |n| {
        total += n;
        total
    };
    let mut future = std::pin::pin!(apply(&mut add, 3));
    assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(8));
}
