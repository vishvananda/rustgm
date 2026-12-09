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

fn increment(value: &mut u32) {
    *value += 3;
}

fn get(value: &u32) -> u32 {
    *value
}

struct Tally {
    value: u32,
}

async fn ready(pending: bool, seed: u32) -> u32 {
    let first = {
        let mut tally = Tally { value: seed * 2 };
        increment(&mut tally.value);
        get(&tally.value)
    };
    let step = Step(pending).await;
    let last = {
        let value = first + step;
        let borrowed = &value;
        *borrowed + get(&value)
    };
    first + last
}

fn main() {
    let mut context = Context::from_waker(Waker::noop());
    for pending in [true, false] {
        let seed = if pending { 5 } else { 8 };
        let mut future = std::pin::pin!(ready(pending, seed));
        if pending {
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        }
        let expected = if pending { 53 } else { 71 };
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
    }
    println!("stack borrows end on their side of the suspension");
}
