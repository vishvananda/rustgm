#![feature(async_fn_traits)]

use std::{
    future::Future,
    ops::{AsyncFn, AsyncFnOnce},
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static DROPS: AtomicU32 = AtomicU32::new(0);

struct Guard(u32);

impl Guard {
    fn tag(&self) -> u32 {
        self.0
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let before = DROPS.load(Ordering::Relaxed);
        DROPS.store(before * 10 + self.0, Ordering::Relaxed);
    }
}

struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        if this.0 {
            Poll::Ready(())
        } else {
            this.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

pub fn main() {
    let guard = Guard(1);
    let closure = async move || {
        YieldOnce(false).await;
        guard.tag()
    };
    let mut cx = Context::from_waker(Waker::noop());
    {
        let mut borrowed = std::pin::pin!(AsyncFn::async_call(&closure, ()));
        assert_eq!(borrowed.as_mut().poll(&mut cx), Poll::Pending);
        assert_eq!(borrowed.as_mut().poll(&mut cx), Poll::Ready(1));
    }
    assert_eq!(DROPS.load(Ordering::Relaxed), 0);
    let dormant = AsyncFnOnce::async_call_once(closure, ());
    assert_eq!(DROPS.load(Ordering::Relaxed), 0);
    drop(dormant);
    assert_eq!(DROPS.load(Ordering::Relaxed), 1);

    let guard = Guard(2);
    let closure = async move || {
        YieldOnce(false).await;
        guard.tag()
    };
    {
        let mut owned = std::pin::pin!(AsyncFnOnce::async_call_once(closure, ()));
        assert_eq!(owned.as_mut().poll(&mut cx), Poll::Pending);
        assert_eq!(DROPS.load(Ordering::Relaxed), 1);
    }
    assert_eq!(DROPS.load(Ordering::Relaxed), 12);

    let guard = Guard(3);
    let closure = async move || {
        YieldOnce(false).await;
        guard.tag()
    };
    {
        let mut owned = std::pin::pin!(AsyncFnOnce::async_call_once(closure, ()));
        assert_eq!(owned.as_mut().poll(&mut cx), Poll::Pending);
        assert_eq!(owned.as_mut().poll(&mut cx), Poll::Ready(3));
        assert_eq!(DROPS.load(Ordering::Relaxed), 123);
    }
    assert_eq!(DROPS.load(Ordering::Relaxed), 123);
    println!("one async closure lends or transfers its captures according to the call");
}
