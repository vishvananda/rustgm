#![feature(async_drop)]

use std::{
    future::{AsyncDrop, Future, async_drop_in_place},
    mem::ManuallyDrop,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

fn record(tag: u32) {
    let before = TRACE.load(Relaxed);
    TRACE.store(before * 10 + tag, Relaxed);
}

struct Step(bool);
impl Future for Step {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            Poll::Pending
        }
    }
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        record(7);
    }
}

struct Dropee;
impl Drop for Dropee {
    fn drop(&mut self) {
        record(9);
    }
}
impl AsyncDrop for Dropee {
    async fn drop(self: Pin<&mut Self>) {
        let _guard = Guard;
        record(1);
        Step(false).await;
        record(2);
    }
}

fn run(cx: &mut Context<'_>, finish: bool) {
    let mut dropee = ManuallyDrop::new(Dropee);
    let mut future = std::pin::pin!(unsafe { async_drop_in_place(&mut *dropee) });
    assert_eq!(future.as_mut().poll(cx), Poll::Pending);
    if finish {
        assert_eq!(future.as_mut().poll(cx), Poll::Ready(()));
        assert_eq!(future.as_mut().poll(cx), Poll::Ready(()));
    }
}

pub fn main() {
    let mut cx = Context::from_waker(Waker::noop());
    run(&mut cx, false);
    assert_eq!(TRACE.load(Relaxed), 1);
    TRACE.store(0, Relaxed);
    run(&mut cx, true);
    assert_eq!(TRACE.load(Relaxed), 127);
    println!("ordinary cancellation does not run a pending async cleanup");
}
