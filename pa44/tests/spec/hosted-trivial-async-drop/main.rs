#![feature(async_drop)]

use std::{
    future::{Future, async_drop_in_place},
    task::{Context, Poll, Waker},
};

pub fn main() {
    let mut value = (23u32, 19u32);
    {
        let mut pending = std::pin::pin!(unsafe { async_drop_in_place(&mut value) });
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(pending.as_mut().poll(&mut context), Poll::Ready(()));
    }
    assert_eq!(value, (23, 19));
    println!("the actual async cleanup helper completes without destroying a trivial target");
}
