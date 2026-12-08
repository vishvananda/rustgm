use std::{
    future::Future,
    panic::{AssertUnwindSafe, catch_unwind, panic_any, set_hook},
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Guard {
    digit: u32,
    fail: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let previous = TRACE.load(Ordering::Relaxed);
        TRACE.store(previous * 10 + self.digit, Ordering::Relaxed);
        if self.fail {
            panic_any(17u32);
        }
    }
}

struct Pause(bool);
impl Future for Pause {
    type Output = u32;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u32> {
        let state = unsafe { self.get_unchecked_mut() };
        if state.0 {
            Poll::Ready(29)
        } else {
            state.0 = true;
            Poll::Pending
        }
    }
}

async fn work(fail: bool) -> u32 {
    let answer = Pause(false).await;
    let _outer = Guard {
        digit: 4,
        fail: false,
    };
    {
        let _inner = Guard { digit: 3, fail };
    }
    answer
}

fn check(fail: bool) {
    TRACE.store(0, Ordering::Relaxed);
    let mut future = work(fail);
    let mut pin = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());

    assert!(pin.as_mut().poll(&mut context).is_pending());
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    let result = catch_unwind(AssertUnwindSafe(|| pin.as_mut().poll(&mut context)));
    if fail {
        assert_eq!(result.unwrap_err().downcast_ref::<u32>(), Some(&17));
    } else {
        assert_eq!(result.unwrap(), Poll::Ready(29));
    }
    drop(future);
    assert_eq!(TRACE.load(Ordering::Relaxed), 34);
}

fn main() {
    set_hook(Box::new(|_| {}));
    check(false);
    check(true);
    println!("async stack cleanup runs exactly once on both normal and unwinding exit");
}
