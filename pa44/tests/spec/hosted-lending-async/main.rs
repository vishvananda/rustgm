use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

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

trait Counter {
    async fn bump(&mut self, amount: u32) -> u32;
}

struct Tally(u32);

impl Counter for Tally {
    async fn bump(&mut self, amount: u32) -> u32 {
        Step(true).await;
        self.0 += amount;
        self.0
    }
}

async fn through_trait(counter: &mut impl Counter, amount: u32) -> u32 {
    counter.bump(amount).await
}

async fn invoke(callable: &mut impl AsyncFnMut(u32) -> u32, amount: u32) -> u32 {
    callable(amount).await
}

pub fn main() {
    let mut tally = Tally(5);
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut call = async |increment| through_trait(&mut tally, increment).await;
        for (increment, expected) in [(3, 8), (4, 12)] {
            let mut future = std::pin::pin!(invoke(&mut call, increment));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
        }
    }
    assert_eq!(tally.0, 12);
    println!("a lending async closure calls the selected async trait method twice");
}
