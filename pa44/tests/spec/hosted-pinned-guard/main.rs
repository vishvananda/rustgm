use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

static ADDRESS: AtomicUsize = AtomicUsize::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);

struct Guard(u32);

fn address(value: &mut Guard) -> usize {
    (value as *mut Guard) as usize
}

impl Drop for Guard {
    fn drop(&mut self) {
        assert_eq!(address(self), ADDRESS.load(Relaxed));
        DROPPED.store(DROPPED.load(Relaxed) * 10 + self.0, Relaxed);
    }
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

async fn work() {
    let mut owner = Guard(3);
    let loan = &mut owner;
    ADDRESS.store(address(loan), Relaxed);
    Step(true).await;
    loan.0 = 7;
}

pub fn main() {
    let mut context = Context::from_waker(Waker::noop());
    drop(work());
    assert_eq!(DROPPED.load(Relaxed), 0);
    for complete in [false, true] {
        DROPPED.store(0, Relaxed);
        {
            let mut future = std::pin::pin!(work());
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(DROPPED.load(Relaxed), 0);
            if complete {
                assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(()));
                assert_eq!(DROPPED.load(Relaxed), 7);
            }
        }
        assert_eq!(DROPPED.load(Relaxed), if complete { 7 } else { 3 });
    }
    println!("the same pinned owner is destroyed in place on completion and cancellation");
}
