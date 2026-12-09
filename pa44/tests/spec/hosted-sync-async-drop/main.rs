#![feature(async_drop)]

use std::{
    future::{Future, async_drop_in_place},
    mem::ManuallyDrop,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        TRACE.store(TRACE.load(Relaxed) * 10 + self.0, Relaxed);
    }
}

pub fn main() {
    let mut value = ManuallyDrop::new((Guard(4), Guard(2)));
    drop(unsafe { async_drop_in_place(&mut *value) });
    assert_eq!(TRACE.load(Relaxed), 0);
    {
        let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
        assert_eq!(TRACE.load(Relaxed), 42);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
        assert_eq!(TRACE.load(Relaxed), 42);
    }
    assert_eq!(TRACE.load(Relaxed), 42);
    println!("a synchronous dropee uses ordinary drop order on the first cleanup poll");
}
