#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]

extern crate base;

#[cfg(not(rustc_oracle))]
use base::{Context, Future, Pin, Poll};
#[cfg(rustc_oracle)]
use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

fn observe(early: bool) -> (u8, u32, u32) {
    let mut future = base::owned(early);
    #[cfg(not(rustc_oracle))]
    let marker = ();
    #[cfg(not(rustc_oracle))]
    let (pinned, mut context) = (
        Pin {
            pointer: &mut future,
        },
        Context { _marker: &marker },
    );
    #[cfg(rustc_oracle)]
    let (pinned, mut context) = (
        unsafe { Pin::new_unchecked(&mut future) },
        Context::from_waker(Waker::noop()),
    );
    let (digit, while_owned) = match Future::poll(pinned, &mut context) {
        Poll::Ready(value) => (value.0, base::trace()),
        Poll::Pending => (0, 0),
    };
    (digit, while_owned, base::trace())
}

#[cfg(rustc_oracle)]
fn main() {
    for early in [true, false] {
        let (digit, while_owned, after) = observe(early);
        println!("{digit} {while_owned} {after}");
    }
}

#[cfg(not(rustc_oracle))]
unsafe extern "C" {
    fn report_future(digit: u8, while_owned: u32, after: u32);
}

#[cfg(not(rustc_oracle))]
#[unsafe(no_mangle)]
pub extern "C" fn inspect_future(early: bool) {
    let (digit, while_owned, after) = observe(early);
    unsafe { report_future(digit, while_owned, after) };
}
