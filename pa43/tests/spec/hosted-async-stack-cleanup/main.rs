use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct DropDigit(u32);
impl Drop for DropDigit {
    fn drop(&mut self) {
        let old = TRACE.load(Ordering::Relaxed);
        TRACE.store(old * 10 + self.0, Ordering::Relaxed);
    }
}

struct Pause(bool);
impl Future for Pause {
    type Output = u32;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u32> {
        let this = unsafe { self.get_unchecked_mut() };
        if this.0 {
            Poll::Ready(11)
        } else {
            this.0 = true;
            Poll::Pending
        }
    }
}

async fn run(take: bool) -> u32 {
    if take {
        let _outer = DropDigit(1);
        let _inner = DropDigit(2);
    }
    let first = Pause(false).await;
    {
        let _ended_before_await = DropDigit(3);
    }
    let second = Pause(false).await;
    DropDigit(5);
    let _ended_at_completion = DropDigit(4);
    first * 10 + second
}

fn check(take: bool, first: u32, second: u32) {
    TRACE.store(0, Ordering::Relaxed);
    let mut future = run(take);
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    let mut future = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(TRACE.load(Ordering::Relaxed), first);
    assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(TRACE.load(Ordering::Relaxed), second);
    assert_eq!(future.poll(&mut context), Poll::Ready(121));
    assert_eq!(TRACE.load(Ordering::Relaxed), second * 100 + 54);
}

fn main() {
    check(true, 21, 213);
    check(false, 0, 3);
    println!("async stack scopes clean up before either await and on completion");
}
