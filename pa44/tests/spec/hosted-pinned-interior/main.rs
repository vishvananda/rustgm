use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Step(bool);

impl Future for Step {
    type Output = u32;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u32> {
        let this = self.get_mut();
        if this.0 {
            this.0 = false;
            Poll::Pending
        } else {
            Poll::Ready(7)
        }
    }
}

fn remember(reference: &mut u32) -> *const u32 {
    &*reference
}

async fn retained(seed: u32, pending: bool) -> u32 {
    let mut value = seed;
    let loan = &mut value;
    let address = remember(loan);
    let step = Step(pending).await;
    assert!(std::ptr::eq(address, remember(loan)));
    *loan += step;
    value
}

pub fn main() {
    let mut context = Context::from_waker(Waker::noop());
    for pending in [false, true] {
        let mut future = std::pin::pin!(retained(5, pending));
        if pending {
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        }
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(12));
    }
    println!("the frame referent stays at its pinned address");
}
