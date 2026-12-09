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

async fn retained(value: &mut u32, pending: bool) -> u32 {
    let before = *value;
    let step = Step(pending).await;
    *value += step;
    before * 10 + *value
}

pub fn main() {
    let mut context = Context::from_waker(Waker::noop());
    for pending in [false, true] {
        let mut value = 5;
        {
            let mut future = std::pin::pin!(retained(&mut value, pending));
            if pending {
                assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            }
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(62));
        }
        assert_eq!(value, 12);
    }
    println!("the caller's mutable loan survives suspension");
}
