#![feature(async_drop)]
use std::{
    future::{AsyncDrop, Future, async_drop_in_place},
    mem::ManuallyDrop,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Waker},
};
static TRACE: AtomicU32 = AtomicU32::new(0);
fn record(tag: u32) {
    let before = TRACE.load(Ordering::Relaxed);
    TRACE.store(before * 10 + tag, Ordering::Relaxed);
}
struct Leaf(u32);
impl Drop for Leaf {
    fn drop(&mut self) {
        record(self.0 + 5);
    }
}
impl AsyncDrop for Leaf {
    async fn drop(self: Pin<&mut Self>) {
        record(self.0);
        if self.0 == 3 {
            panic!("leaf");
        }
    }
}
struct Root(Leaf, Leaf, Leaf);
impl Drop for Root {
    fn drop(&mut self) {
        record(9);
    }
}
impl AsyncDrop for Root {
    async fn drop(self: Pin<&mut Self>) {
        record(1);
        if cfg!(parent_panic) {
            panic!("root");
        }
    }
}
pub fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let observed = std::panic::catch_unwind(|| {
        let mut root = ManuallyDrop::new(Root(Leaf(2), Leaf(3), Leaf(4)));
        let mut future = std::pin::pin!(unsafe { async_drop_in_place(&mut *root) });
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
    })
    .expect_err("authored async destructor must panic");
    let error = observed
        .downcast_ref::<&str>()
        .expect("actual panic payload");
    println!("{error} {}", TRACE.load(Ordering::Relaxed));
}
