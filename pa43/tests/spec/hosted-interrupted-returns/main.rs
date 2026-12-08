#![feature(coroutines, coroutine_trait, stmt_expr_attributes)]

use std::{
    future::Future,
    ops::{Coroutine, CoroutineState},
    panic::{AssertUnwindSafe, catch_unwind, panic_any, set_hook},
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Mark {
    digit: u32,
    fail: bool,
}

impl Drop for Mark {
    fn drop(&mut self) {
        let trace = TRACE.load(Ordering::Relaxed);
        TRACE.store(trace * 10 + self.digit, Ordering::Relaxed);
        if self.fail {
            panic_any(17u32);
        }
    }
}

struct Pause(bool);
impl Future for Pause {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        let state = unsafe { self.get_unchecked_mut() };
        if state.0 {
            Poll::Ready(())
        } else {
            state.0 = true;
            Poll::Pending
        }
    }
}

async fn delayed(fail: bool, early: bool) -> Mark {
    Pause(false).await;
    let _guard = Mark { digit: 3, fail };
    if early {
        return Mark {
            digit: 7,
            fail: false,
        };
    }
    Mark {
        digit: 8,
        fail: false,
    }
}

fn check_async(fail: bool, early: bool) {
    TRACE.store(0, Ordering::Relaxed);
    let mut future = delayed(fail, early);
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());
    assert!(receiver.as_mut().poll(&mut context).is_pending());
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    let outcome = catch_unwind(AssertUnwindSafe(|| receiver.poll(&mut context)));
    match outcome {
        Err(payload) => {
            assert!(fail);
            assert_eq!(payload.downcast_ref::<u32>(), Some(&17));
            drop(future);
            assert_eq!(TRACE.load(Ordering::Relaxed), 3);
        }
        Ok(Poll::Ready(mark)) => {
            assert!(!fail);
            drop(future);
            assert_eq!(TRACE.load(Ordering::Relaxed), 3);
            drop(mark);
            assert_eq!(TRACE.load(Ordering::Relaxed), if early { 37 } else { 38 });
        }
        Ok(Poll::Pending) => panic!("second poll must finish"),
    }
}

fn check_coroutine(fail: bool, early: bool) {
    TRACE.store(0, Ordering::Relaxed);
    let mut coroutine = #[coroutine]
    static move || {
        yield 1u8;
        let _guard = Mark { digit: 4, fail };
        if early {
            return Mark {
                digit: 7,
                fail: false,
            };
        }
        Mark {
            digit: 8,
            fail: false,
        }
    };
    let mut frame = unsafe { Pin::new_unchecked(&mut coroutine) };
    match frame.as_mut().resume(()) {
        CoroutineState::Yielded(1) => {}
        _ => panic!("first resume must yield 1"),
    }
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    let outcome = catch_unwind(AssertUnwindSafe(|| frame.resume(())));
    match outcome {
        Err(payload) => {
            assert!(fail);
            assert_eq!(payload.downcast_ref::<u32>(), Some(&17));
            drop(coroutine);
            assert_eq!(TRACE.load(Ordering::Relaxed), 4);
        }
        Ok(CoroutineState::Complete(mark)) => {
            assert!(!fail);
            drop(coroutine);
            assert_eq!(TRACE.load(Ordering::Relaxed), 4);
            drop(mark);
            assert_eq!(TRACE.load(Ordering::Relaxed), if early { 47 } else { 48 });
        }
        Ok(CoroutineState::Yielded(_)) => panic!("second resume must finish"),
    }
}

fn main() {
    set_hook(Box::new(|_| {}));
    check_async(false, false);
    check_async(false, true);
    check_async(true, false);
    check_async(true, true);
    check_coroutine(false, false);
    check_coroutine(false, true);
    check_coroutine(true, false);
    check_coroutine(true, true);
    println!("only successful async and coroutine returns deliver the owned output");
}
