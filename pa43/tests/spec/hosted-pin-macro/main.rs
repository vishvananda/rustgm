use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::{Context, Poll, Waker},
};

async fn handshake(saved: u8) -> u8 {
    let mut pending = true;
    let reply = poll_fn(move |_| {
        if pending {
            pending = false;
            Poll::Pending
        } else {
            Poll::Ready(31)
        }
    })
    .await;
    saved + reply
}

fn main() {
    let mut pinned = pin!(handshake(17));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(pinned.as_mut().poll(&mut cx), Poll::Pending);
    assert_eq!(pinned.as_mut().poll(&mut cx), Poll::Ready(48));
    println!("original pin macro resumed the borrowed future: 48");
}
