use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

fn assert_send<F: Future + Send>(f: F) -> F {
    f
}

fn main() {
    let mut fut = Box::pin(assert_send(async_send_dep::ready_val(41)));
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    match Pin::as_mut(&mut fut).poll(&mut cx) {
        Poll::Ready(v) => assert_eq!(v, 42),
        Poll::Pending => panic!("unexpected pending"),
    }
}
