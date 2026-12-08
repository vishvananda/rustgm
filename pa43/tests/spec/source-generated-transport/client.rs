use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

fn main() {
    let mut context = Context::from_waker(Waker::noop());
    let mut first = pin!(base::ready(41_u32));
    let mut second = pin!(base::ready(0x1_0000_0007_u64));
    assert_eq!(first.as_mut().poll(&mut context), Poll::Ready(41));
    assert_eq!(
        second.as_mut().poll(&mut context),
        Poll::Ready(0x1_0000_0007)
    );
    println!("separate client polled both generated future instances");
}
