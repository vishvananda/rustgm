use std::{
    future::{Future, poll_fn},
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

fn digit(value: u32) {
    TRACE.store(TRACE.load(Relaxed) * 10 + value, Relaxed);
}

#[derive(Debug, PartialEq)]
struct Inner(u8);

#[derive(Debug, PartialEq)]
struct Outer(u8);

impl From<Inner> for Outer {
    fn from(value: Inner) -> Self {
        digit(4);
        Self(value.0 + 1)
    }
}

struct StackOnly;

impl Drop for StackOnly {
    fn drop(&mut self) {
        digit(6);
    }
}

async fn request(fail: bool) -> Result<u8, Outer> {
    let mut waiting = true;
    let received = poll_fn(move |_| {
        if waiting {
            waiting = false;
            digit(1);
            Poll::Pending
        } else if fail {
            digit(2);
            Poll::Ready(Err(Inner(40)))
        } else {
            digit(3);
            Poll::Ready(Ok(29))
        }
    })
    .await;
    let _owned = StackOnly;
    let value = received?;
    digit(5);
    Ok(value + 2)
}

fn main() {
    let mut cx = Context::from_waker(Waker::noop());
    let mut failure = request(true);
    let mut failure = unsafe { Pin::new_unchecked(&mut failure) };
    assert_eq!(TRACE.load(Relaxed), 0);
    assert_eq!(failure.as_mut().poll(&mut cx), Poll::Pending);
    assert_eq!(TRACE.load(Relaxed), 1);
    assert_eq!(failure.as_mut().poll(&mut cx), Poll::Ready(Err(Outer(41))));
    let failed = TRACE.swap(0, Relaxed);
    assert_eq!(failed, 1246);

    let mut success = request(false);
    let mut success = unsafe { Pin::new_unchecked(&mut success) };
    assert_eq!(TRACE.load(Relaxed), 0);
    assert_eq!(success.as_mut().poll(&mut cx), Poll::Pending);
    assert_eq!(TRACE.load(Relaxed), 1);
    assert_eq!(success.as_mut().poll(&mut cx), Poll::Ready(Ok(31)));
    let passed = TRACE.load(Relaxed);
    assert_eq!(passed, 1356);
    println!("{failed} {passed}");
}
