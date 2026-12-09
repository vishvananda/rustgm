use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Row {
    values: [u32; 2],
}

static ROWS: [Row; 2] = [Row { values: [3, 5] }, Row { values: [11, 17] }];
static MARKER: u32 = 19;

struct Step {
    index: usize,
    pending: bool,
}

impl Future for Step {
    type Output = usize;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<usize> {
        let step = self.get_mut();
        if step.pending {
            step.pending = false;
            Poll::Pending
        } else {
            Poll::Ready(step.index)
        }
    }
}

async fn select(first: usize, second: usize, pending: bool) -> u32 {
    let before = ROWS[first].values[0];
    let column = Step {
        index: second,
        pending,
    }
    .await;
    before * 100 + ROWS[1 - first].values[column]
}

async fn immediately_ready() -> u32 {
    MARKER
}

fn check(first: usize, second: usize, pending: bool, expected: u32) {
    let mut future = std::pin::pin!(select(first, second, pending));
    let mut context = Context::from_waker(Waker::noop());
    if pending {
        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
    }
    assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
}

fn main() {
    check(0, 1, true, 317);
    check(1, 0, true, 1103);
    check(1, 1, false, 1105);
    let mut ready = std::pin::pin!(immediately_ready());
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(ready.as_mut().poll(&mut context), Poll::Ready(19));
    println!("async polls read the selected static fields before and after suspension");
}
