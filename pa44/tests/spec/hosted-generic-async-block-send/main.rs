use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

fn assert_send_static<F: Future + Send + 'static>(f: F) -> F {
    f
}

// Generic zero-capture async block must satisfy Send + 'static even when T is
// not captured by value (tokio-util / hyper).
fn poll_generic_async_block<T>() -> usize {
    let fut = assert_send_static(async { std::mem::size_of::<T>() });
    block_on_ready(fut)
}

#[cfg(not_send)]
fn bad_not_send() {
    use std::rc::Rc;
    let _ = assert_send_static(async {
        let rc = Rc::new(1u32);
        let v = async { std::mem::size_of::<u8>() }.await;
        v + *rc as usize
    });
}

fn block_on_ready<F: Future>(fut: F) -> F::Output {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = Box::pin(fut);
    match Pin::as_mut(&mut fut).poll(&mut cx) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("unexpected pending"),
    }
}

fn main() {
    let total = poll_generic_async_block::<u32>() + poll_generic_async_block::<u64>();
    assert_eq!(total, 12);
    println!("{total}");
}
