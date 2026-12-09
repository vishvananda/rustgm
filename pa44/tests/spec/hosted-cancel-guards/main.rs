use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        let before = TRACE.load(Ordering::Relaxed);
        TRACE.store(before * 10 + self.0, Ordering::Relaxed);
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

async fn two_sites(input: Guard) {
    let first = Guard(2);
    Step(true).await;
    let second = Guard(3);
    Step(true).await;
    drop(second);
    drop(first);
    drop(input);
}

pub fn main() {
    let mut context = Context::from_waker(Waker::noop());
    for count in [0, 1, 2, 3] {
        TRACE.store(0, Ordering::Relaxed);
        {
            let mut future = std::pin::pin!(two_sites(Guard(1)));
            for poll in 0..count {
                let expected = if poll < 2 { Poll::Pending } else { Poll::Ready(()) };
                assert_eq!(future.as_mut().poll(&mut context), expected);
            }
            assert_eq!(TRACE.load(Ordering::Relaxed), if count == 3 { 321 } else { 0 });
        }
        let expected = match count {
            0 => 1,
            1 => 21,
            _ => 321,
        };
        assert_eq!(TRACE.load(Ordering::Relaxed), expected);
    }
    println!("cancellation drops exactly the active owners");
}
