#![feature(async_drop)]

use std::{
    future::{AsyncDrop, Future, async_drop_in_place},
    mem::ManuallyDrop,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

fn mark(tag: u32) {
    TRACE.store(TRACE.load(Relaxed) * 10 + tag, Relaxed);
}

struct Step(bool);

impl Future for Step {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            self.0 = false;
            context.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }
}

struct Leaf(u32);

impl AsyncDrop for Leaf {
    async fn drop(self: Pin<&mut Self>) {
        mark(self.0);
        Step(true).await;
        mark(self.0 + 4);
        #[cfg(enum_leaf_unwind)]
        if self.0 == 2 {
            panic!("active child");
        }
    }
}

impl Drop for Leaf {
    fn drop(&mut self) {
        mark(self.0 + 5);
    }
}

#[allow(dead_code)]
enum Choice {
    Pair(Leaf, Leaf),
    One { _leaf: Leaf },
    Empty,
}

#[cfg(enum_root_unwind)]
impl AsyncDrop for Choice {
    async fn drop(self: Pin<&mut Self>) {
        mark(1);
        Step(true).await;
        mark(5);
        panic!("enum root");
    }
}

#[cfg(enum_root_unwind)]
impl Drop for Choice {
    fn drop(&mut self) {
        mark(6);
    }
}

struct Tail;

impl Drop for Tail {
    fn drop(&mut self) {
        mark(9);
    }
}

#[cfg(not(any(enum_leaf_unwind, enum_root_unwind)))]
fn observe<T>(value: T, pending: &[u32], done: u32) {
    TRACE.store(0, Relaxed);
    let mut value = ManuallyDrop::new(value);
    let mut context = Context::from_waker(Waker::noop());
    let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
    assert_eq!(TRACE.load(Relaxed), 0);
    for &trace in pending {
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Relaxed), trace);
    }
    assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
    assert_eq!(TRACE.load(Relaxed), done);
}

#[cfg(not(any(enum_leaf_unwind, enum_root_unwind)))]
pub fn main() {
    observe(Choice::Pair(Leaf(2), Leaf(3)), &[2, 263], 2637);
    observe(
        (Tail, Choice::One { _leaf: Leaf(4) }, Tail, Tail),
        &[94],
        94899,
    );
    observe(Choice::Empty, &[], 0);
    println!("async cleanup resumes only the active enum fields");
}

#[cfg(any(enum_leaf_unwind, enum_root_unwind))]
pub fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let error = std::panic::catch_unwind(|| {
        let mut value = ManuallyDrop::new((Choice::Pair(Leaf(2), Leaf(3)), Tail));
        let mut context = Context::from_waker(Waker::noop());
        let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        let pending = if cfg!(enum_root_unwind) { 1 } else { 2 };
        assert_eq!(TRACE.load(Relaxed), pending);
        cleanup.as_mut().poll(&mut context)
    })
    .expect_err("actual enum destructor must panic");
    let payload = error.downcast_ref::<&str>().expect("actual panic payload");
    let trace = TRACE.load(Relaxed);
    if cfg!(enum_root_unwind) {
        assert_eq!((*payload, trace), ("enum root", 15789));
    } else {
        assert_eq!((*payload, trace), ("active child", 2689));
    }
    println!("{payload} {trace}");
}
