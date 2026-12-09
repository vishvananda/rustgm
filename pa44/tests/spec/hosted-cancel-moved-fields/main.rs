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

struct Pair {
    first: Guard,
    _second: Guard,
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

async fn holds(_left: Guard, _right: Guard, moves: bool) {
    let pair = Pair {
        first: Guard(3),
        _second: Guard(4),
    };
    if moves {
        drop(pair.first);
    }
    Pause(true).await;
}

pub fn main() {
    TRACE.store(0, Relaxed);
    drop(holds(Guard(1), Guard(2), false));
    assert_eq!(TRACE.load(Relaxed), 12);

    let mut context = Context::from_waker(Waker::noop());
    for (moves, complete) in [(false, false), (true, false), (false, true), (true, true)] {
        TRACE.store(0, Relaxed);
        {
            let mut future = std::pin::pin!(holds(Guard(1), Guard(2), moves));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(TRACE.load(Relaxed), if moves { 3 } else { 0 });
            if complete {
                assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(()));
                assert_eq!(TRACE.load(Relaxed), 3421);
            }
        }
        assert_eq!(TRACE.load(Relaxed), 3421);
    }
    println!("cancellation keeps the active field flags and source drop order");
}
