use std::{
    future::Future,
    pin::Pin,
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

struct Pause(bool);

impl Future for Pause {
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

async fn partially_moved(_input: Guard) {
    let pair = (Guard(2), Guard(3));
    drop(pair.0);
    Pause(true).await;
}

pub fn main() {
    let mut context = Context::from_waker(Waker::noop());
    for finish in [false, true] {
        TRACE.store(0, Relaxed);
        {
            let mut future = std::pin::pin!(partially_moved(Guard(1)));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(TRACE.load(Relaxed), 2);
            if finish {
                assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(()));
                assert_eq!(TRACE.load(Relaxed), 231);
            }
        }
        assert_eq!(TRACE.load(Relaxed), 231);
    }
    println!("a definitely moved field is not destroyed again");
}
