#![feature(async_drop)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    future::{AsyncDrop, Future, async_drop_in_place},
    mem::ManuallyDrop,
    pin::Pin,
    sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);
static WATCH: AtomicUsize = AtomicUsize::new(0);

fn record(tag: u32) {
    TRACE.store(TRACE.load(Relaxed) * 10 + tag, Relaxed);
}

struct WatchingAllocator;

unsafe impl GlobalAlloc for WatchingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // The caller supplies GlobalAlloc's valid layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr as usize == WATCH.load(Relaxed) {
            record(7);
        }
        // The caller supplies the matching allocation and layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: WatchingAllocator = WatchingAllocator;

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

impl Drop for Leaf {
    fn drop(&mut self) {
        record(9);
    }
}

impl AsyncDrop for Leaf {
    async fn drop(self: Pin<&mut Self>) {
        record(self.0);
        Step(true).await;
        record(self.0 + 4);
        #[cfg(box_unwind)]
        panic!("boxed destructor");
    }
}

#[cfg(box_unwind)]
struct Tail;

#[cfg(box_unwind)]
impl Drop for Tail {
    fn drop(&mut self) {
        record(8);
    }
}

#[cfg(not(box_unwind))]
pub fn main() {
    let owned = Box::new(Leaf(2));
    WATCH.store(&*owned as *const Leaf as usize, Relaxed);
    let mut value = ManuallyDrop::new(owned);
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
        assert_eq!(TRACE.load(Relaxed), 0);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Relaxed), 2);
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Ready(()));
    }
    WATCH.store(0, Relaxed);
    assert_eq!(TRACE.load(Relaxed), 267);
    println!("Box released after resuming its owned destructor");
}

#[cfg(box_unwind)]
pub fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let owned = Box::new(Leaf(2));
    WATCH.store(&*owned as *const Leaf as usize, Relaxed);
    let mut value = ManuallyDrop::new((owned, Tail));
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut cleanup = std::pin::pin!(unsafe { async_drop_in_place(&mut *value) });
        assert_eq!(cleanup.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(TRACE.load(Relaxed), 2);
        let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cleanup.as_mut().poll(&mut context)
        }));
        let payload = error.expect_err("authored boxed destructor must panic");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"boxed destructor"));
    }
    WATCH.store(0, Relaxed);
    assert_eq!(TRACE.load(Relaxed), 2678);
    println!("Box released before the enclosing unwind suffix");
}
