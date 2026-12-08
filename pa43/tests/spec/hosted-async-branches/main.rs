use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Step {
    tag: u32,
    value: Option<u32>,
    waiting: bool,
}

impl Future for Step {
    type Output = Option<u32>;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        let step = self.get_mut();
        let trace = TRACE.load(Ordering::Relaxed);
        TRACE.store(trace * 10 + step.tag, Ordering::Relaxed);
        if step.waiting {
            step.waiting = false;
            Poll::Pending
        } else {
            Poll::Ready(step.value)
        }
    }
}

async fn compute(up: bool) -> u32 {
    let mut total = if up {
        Step {
            tag: 1,
            value: Some(4),
            waiting: true,
        }
        .await
        .unwrap()
    } else {
        Step {
            tag: 2,
            value: Some(9),
            waiting: true,
        }
        .await
        .unwrap()
    };
    let mut index = 0;
    loop {
        index += 1;
        let value = if index < 3 { Some(index * 10) } else { None };
        match (Step {
            tag: 3,
            value,
            waiting: true,
        })
        .await
        {
            Some(10) => {
                total += 10;
                continue;
            }
            Some(value) => total += value,
            None => break total,
        }
    }
}

fn check(up: bool, expected: u32, trace: u32) {
    TRACE.store(0, Ordering::Relaxed);
    let mut future = compute(up);
    let mut pin = unsafe { Pin::new_unchecked(&mut future) };
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..4 {
        assert_eq!(pin.as_mut().poll(&mut cx), Poll::Pending);
    }
    assert_eq!(pin.as_mut().poll(&mut cx), Poll::Ready(expected));
    assert_eq!(TRACE.load(Ordering::Relaxed), trace);
}

fn main() {
    check(true, 34, 11333333);
    check(false, 39, 22333333);
    println!("async branches join and reenter the same awaited match before exiting");
}
