#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]

extern crate base;

#[cfg(not(rustc_oracle))]
use base::{Context, Future, Pin, Poll};
#[cfg(rustc_oracle)]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

#[cfg(not(rustc_oracle))]
fn context(marker: &()) -> Context<'_> {
    Context { _marker: marker }
}

#[cfg(rustc_oracle)]
fn context(_: &()) -> Context<'static> {
    Context::from_waker(Waker::noop())
}

fn pinned<T>(future: &mut T) -> Pin<&mut T> {
    #[cfg(rustc_oracle)]
    return unsafe { Pin::new_unchecked(future) };
    #[cfg(not(rustc_oracle))]
    Pin { pointer: future }
}

#[unsafe(no_mangle)]
pub extern "C" fn resume(value: u32) -> u32 {
    let mut future = base::suspends(value);
    let marker = ();
    let mut context = context(&marker);
    match Future::poll(pinned(&mut future), &mut context) {
        Poll::Ready(_) => 0,
        Poll::Pending => match Future::poll(pinned(&mut future), &mut context) {
            Poll::Ready(result) => result,
            Poll::Pending => 1,
        },
    }
}

#[cfg(rustc_oracle)]
fn main() {
    assert_eq!(resume(37), 37);
    assert_eq!(resume(0x8000_0007), 0x8000_0007);
    println!("separate client resumed the imported future after pending");
}
