use std::{
    future::Future,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        let old = TRACE.load(Ordering::Relaxed);
        TRACE.store(old * 10 + self.0, Ordering::Relaxed);
    }
}

pub fn main() {
    {
        let guard = Guard(1);
        let consume = async move || {
            drop(guard);
            7
        };
        let future = consume();
        assert_eq!(TRACE.load(Ordering::Relaxed), 0);
        drop(future);
        assert_eq!(TRACE.load(Ordering::Relaxed), 1);
    }

    let guard = Guard(2);
    let consume = async move || {
        drop(guard);
        7
    };
    {
        let mut future = std::pin::pin!(consume());
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(7));
    }
    assert_eq!(TRACE.load(Ordering::Relaxed), 12);
    println!("an owning async closure drops its transferred capture once");
}
