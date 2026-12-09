use std::{
    future::Future,
    panic::{catch_unwind, panic_any, set_hook},
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

fn trace(value: u32) {
    TRACE.store(TRACE.load(Relaxed) * 10 + value, Relaxed);
}

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        trace(self.0);
    }
}

struct Child {
    was_polled: bool,
    mode: u32,
}

impl Future for Child {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        if !this.was_polled {
            this.was_polled = true;
            return Poll::Pending;
        }
        if this.mode == 1 {
            panic_any(71u32);
        }
        Poll::Ready(())
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        trace(5);
        if self.mode == 2 || self.mode == 3 {
            panic_any(70u32 + self.mode);
        }
    }
}

async fn task(_input: Guard, mode: u32) {
    let _local = Guard(3);
    Child {
        was_polled: false,
        mode,
    }
    .await;
}

fn check(mode: u32) {
    TRACE.store(0, Relaxed);
    let result = catch_unwind(|| {
        let mut future = std::pin::pin!(task(Guard(1), mode));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Relaxed), 0);
        if mode != 3 {
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(()));
        }
    });
    match mode {
        0 => assert!(result.is_ok()),
        _ => assert_eq!(
            result.unwrap_err().downcast_ref::<u32>(),
            Some(&(70 + mode))
        ),
    }
    assert_eq!(TRACE.load(Relaxed), 531);
}

pub fn main() {
    set_hook(Box::new(|_| {}));
    for mode in [0, 1, 2, 3] {
        check(mode);
    }
    println!("unwinding destroys the active child and remaining frame owners once");
}
