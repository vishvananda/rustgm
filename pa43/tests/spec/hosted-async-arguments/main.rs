use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

struct Pause(u8);

impl Future for Pause {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let value = unsafe { self.get_unchecked_mut() };
        if value.0 == 0 {
            Poll::Ready(47)
        } else {
            value.0 -= 1;
            Poll::Pending
        }
    }
}

fn observe(a: u8, b: u8, c: u8, d: u8) -> (u8, u8, u8, u8) {
    (a, b, c, d)
}

async unsafe fn evaluate_arguments(source: *mut u8, pending: u8) -> (u8, u8, u8, u8) {
    observe(
        unsafe { *source },
        Pause(pending).await,
        Pause(pending).await,
        unsafe { *source },
    )
}

fn main() {
    let mut byte = 83;
    let pointer = &raw mut byte;
    let mut future = unsafe { evaluate_arguments(pointer, 1) };
    let mut receiver = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *pointer = 58 };
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *pointer = 29 };
    if let Poll::Ready((a, b, c, d)) = receiver.poll(&mut context) {
        println!("{a} {b} {c} {d}");
    } else {
        panic!("unexpected third pending poll");
    }

    unsafe { *pointer = 61 };
    let mut control = unsafe { evaluate_arguments(pointer, 0) };
    let pinned = unsafe { Pin::new_unchecked(&mut control) };
    if let Poll::Ready((a, b, c, d)) = pinned.poll(&mut context) {
        println!("{a} {b} {c} {d}");
    } else {
        panic!("immediate call arguments unexpectedly suspended");
    }
}
