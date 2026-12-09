use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Taken(u32);

struct Pair {
    used_before: Taken,
    used_after: Taken,
}

struct Step(bool);

impl Future for Step {
    type Output = u32;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u32> {
        let step = self.get_mut();
        if step.0 {
            step.0 = false;
            Poll::Pending
        } else {
            Poll::Ready(4)
        }
    }
}

fn take(Taken(value): Taken) -> u32 {
    value
}

async fn run(pending: bool, first_branch: bool) -> u32 {
    let pair = Pair {
        used_before: Taken(3),
        used_after: Taken(7),
    };
    let first = take(pair.used_before);
    // Only used_after remains initialized. Neither field has a destructor.
    // The conversion, pending resume and immediate ready path share the state.
    let added = Step(pending).await;
    if first_branch {
        take(pair.used_after) + first + added
    } else {
        10 * take(pair.used_after) + first + added
    }
}

async fn refill(pending: bool) -> u32 {
    let mut pair = Pair {
        used_before: Taken(3),
        used_after: Taken(7),
    };
    let first = take(pair.used_before);
    pair.used_before = Taken(Step(pending).await);
    let Pair {
        used_before,
        used_after,
    } = pair;
    first + take(used_before) + take(used_after)
}

async fn conditional(pending: bool, selected: bool) -> u32 {
    let mut pair = Pair {
        used_before: Taken(3),
        used_after: Taken(7),
    };
    let first = if selected { take(pair.used_before) } else { 0 };
    pair.used_before = Taken(Step(pending).await);
    let Pair {
        used_before,
        used_after,
    } = pair;
    first + take(used_before) + take(used_after)
}

fn check(pending: bool, first_branch: bool, expected: u32) {
    let mut future = std::pin::pin!(run(pending, first_branch));
    let mut context = Context::from_waker(Waker::noop());
    if pending {
        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
    }
    assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
}

fn main() {
    check(true, true, 14);
    check(true, false, 77);
    check(false, true, 14);
    check(false, false, 77);
    for pending in [false, true] {
        let mut future = std::pin::pin!(refill(pending));
        let mut context = Context::from_waker(Waker::noop());
        if pending {
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        }
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(14));
    }
    for pending in [false, true] {
        for moved in [false, true] {
            let mut future = std::pin::pin!(conditional(pending, moved));
            let mut context = Context::from_waker(Waker::noop());
            if pending {
                assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
            }
            let expected = if moved { 14 } else { 11 };
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
        }
    }
    println!("only the initialized field survives suspension");
}
