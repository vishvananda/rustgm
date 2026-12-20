use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::{Context, Poll, Waker},
};

async fn pause() {
    let mut suspended = false;
    poll_fn(move |_| {
        if suspended {
            Poll::Ready(())
        } else {
            suspended = true;
            Poll::Pending
        }
    })
    .await;
}

async fn display<T: std::fmt::Display>(value: T) {
    pause().await;
    println!("value {value}");
}

fn poll_twice(task: impl Future<Output = ()>) {
    let mut task = pin!(task);
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(task.as_mut().poll(&mut cx), Poll::Pending);
    assert_eq!(task.as_mut().poll(&mut cx), Poll::Ready(()));
}

fn main() {
    poll_twice(display(17u32));
    poll_twice(display("second"));
    poll_twice(async {
        let pair = (21u32, 34u32);
        pause().await;
        println!("pair {pair:?}");
    });
}
