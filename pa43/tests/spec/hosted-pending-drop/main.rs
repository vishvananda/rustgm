use std::cell::Cell;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

struct Ticket<'a> {
    id: u32,
    log: &'a Cell<u32>,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.log.set(self.log.get() * 10 + self.id);
    }
}

async fn jobs(log: &Cell<u32>) {
    for id in 1..=4 {
        let mut waiting = true;
        let ticket = poll_fn(move |_| {
            if waiting {
                waiting = false;
                Poll::Pending
            } else {
                Poll::Ready(Ticket { id, log })
            }
        })
        .await;
        assert_eq!(ticket.id, id);
    }
}

fn main() {
    let mut cx = Context::from_waker(Waker::noop());
    let log = Cell::new(0);
    {
        let mut cancelled = pin!(jobs(&log));
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
        assert_eq!(log.get(), 0);
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(log.get(), 1);
    log.set(0);
    let mut task = pin!(jobs(&log));
    for expected in [0, 1, 12, 123] {
        assert!(task.as_mut().poll(&mut cx).is_pending());
        assert_eq!(log.get(), expected);
    }
    assert!(task.as_mut().poll(&mut cx).is_ready());
    assert_eq!(log.get(), 1234);
}
