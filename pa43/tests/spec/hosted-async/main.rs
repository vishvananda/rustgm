use std::{
    future::{Future, IntoFuture},
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Start(u8);

struct Counter {
    state: u8,
    result: u8,
}

impl IntoFuture for Start {
    type Output = u8;
    type IntoFuture = Counter;

    fn into_future(self) -> Counter {
        Counter {
            state: 0,
            result: self.0,
        }
    }
}

impl Future for Counter {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let counter = unsafe { self.get_unchecked_mut() };
        match counter.state {
            0 => {
                counter.state = 1;
                Poll::Pending
            }
            1 => {
                counter.state = 2;
                Poll::Pending
            }
            _ => Poll::Ready(counter.result),
        }
    }
}

struct SavedPair(u8, u8);

async fn observe(saved: SavedPair) -> (SavedPair, u8) {
    let completed = Start(47).await;
    (saved, completed)
}

fn main() {
    let mut future = observe(SavedPair(83, 9));
    let mut context = Context::from_waker(Waker::noop());
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    match receiver.as_mut().poll(&mut context) {
        Poll::Pending => println!("pending 1"),
        Poll::Ready(_) => panic!("ready in the first poll"),
    }
    match receiver.as_mut().poll(&mut context) {
        Poll::Pending => println!("pending 2"),
        Poll::Ready(_) => panic!("ready in the second poll"),
    }
    match receiver.as_mut().poll(&mut context) {
        Poll::Ready((SavedPair(first, second), result)) => println!("ready {first} {second} {result}"),
        Poll::Pending => panic!("pending in the final poll"),
    }
}
