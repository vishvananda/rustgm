#![feature(async_drop)]

use std::{
    future::{AsyncDrop, Future, async_drop_in_place},
    mem::ManuallyDrop,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

fn record(tag: u32) {
    let before = TRACE.load(Ordering::Relaxed);
    TRACE.store(before * 10 + tag, Ordering::Relaxed);
}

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

struct Child(u32);

impl Drop for Child {
    fn drop(&mut self) {
        record(9);
    }
}

impl AsyncDrop for Child {
    async fn drop(self: Pin<&mut Self>) {
        record(self.0);
        #[cfg(array_suspending_cleanup)]
        {
            Step(true).await;
            record(self.0 + 4);
        }
    }
}

#[cfg(mixed_cleanup)]
struct SyncChild;
#[cfg(mixed_cleanup)]
impl Drop for SyncChild {
    fn drop(&mut self) {
        record(5);
    }
}

#[cfg(mixed_cleanup)]
const EXPECTED: u32 = 12354;
#[cfg(not(mixed_cleanup))]
const EXPECTED: u32 = 1234;

struct Parent {
    _first: Child,
    #[cfg(mixed_cleanup)]
    _middle: SyncChild,
    _second: Child,
}

impl Drop for Parent {
    fn drop(&mut self) {
        record(9);
    }
}

impl AsyncDrop for Parent {
    async fn drop(self: Pin<&mut Self>) {
        record(1);
        Step(true).await;
        record(2);
    }
}

#[cfg(not(any(array_cleanup, array_suspending_cleanup)))]
pub fn main() {
    let mut value = ManuallyDrop::new(Parent {
        _first: Child(3),
        #[cfg(mixed_cleanup)]
        _middle: SyncChild,
        _second: Child(4),
    });
    let mut context = Context::from_waker(Waker::noop());
    {
        // The underlying value remains in place until the cleanup future finishes.
        let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
        assert_eq!(TRACE.load(Ordering::Relaxed), 0);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Ordering::Relaxed), 1);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
        assert_eq!(TRACE.load(Ordering::Relaxed), EXPECTED);
    }
    assert_eq!(TRACE.load(Ordering::Relaxed), EXPECTED);
    println!("async cleanup resumes before recursively dropping fields");
}

#[cfg(array_suspending_cleanup)]
pub fn main() {
    let mut value = ManuallyDrop::new([Child(2), Child(3)]);
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
        assert_eq!(TRACE.load(Ordering::Relaxed), 0);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Ordering::Relaxed), 2);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Ordering::Relaxed), 263);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
    }
    assert_eq!(TRACE.load(Ordering::Relaxed), 2637);
    println!("async cleanup resumes each owned array element in index order");
}

#[cfg(array_cleanup)]
pub fn main() {
    let mut value = ManuallyDrop::new([Child(2), Child(3)]);
    let mut context = Context::from_waker(Waker::noop());
    let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
    assert_eq!(TRACE.load(Ordering::Relaxed), 23);
    println!("async cleanup drops owned array elements in index order");
}
