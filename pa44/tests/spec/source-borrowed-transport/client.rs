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

fn context(marker: &()) -> Context<'_> {
    #[cfg(not(rustc_oracle))]
    return Context { _marker: marker };
    #[cfg(rustc_oracle)]
    {
        let _ = marker;
        Context::from_waker(Waker::noop())
    }
}

fn pinned<T>(future: &mut T) -> Pin<&mut T> {
    #[cfg(rustc_oracle)]
    return unsafe { Pin::new_unchecked(future) };
    #[cfg(not(rustc_oracle))]
    Pin { pointer: future }
}

#[unsafe(no_mangle)]
pub extern "C" fn inspect_borrowed(value: &mut u32, cancel: bool) -> u32 {
    let marker = ();
    let mut context = context(&marker);
    let mut future = base::replace(value, 91);
    match Future::poll(pinned(&mut future), &mut context) {
        Poll::Ready(_) => return 0,
        Poll::Pending => {}
    }
    if cancel {
        return 1;
    }
    match Future::poll(pinned(&mut future), &mut context) {
        Poll::Ready(previous) => previous,
        Poll::Pending => 2,
    }
}

#[cfg(rustc_oracle)]
fn main() {
    let mut retained = 37;
    let finished = inspect_borrowed(&mut retained, false);
    let mut unchanged = 53;
    let cancelled = inspect_borrowed(&mut unchanged, true);
    println!("{finished} {retained}");
    println!("{cancelled} {unchanged}");
}
