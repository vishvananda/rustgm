use std::{
    future::Future,
    ops::Range,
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

async unsafe fn evaluate_tuple(source: *mut u8) -> (u8, u8) {
    (unsafe { *source }, Pause(1).await)
}

async unsafe fn evaluate_array(source: *mut u8) -> [u8; 3] {
    [unsafe { *source }, Pause(1).await, unsafe { *source }]
}

struct Readings {
    awaited: u8,
    last: u8,
    first: u8,
}

async unsafe fn evaluate_fields(source: *mut u8) -> Readings {
    Readings {
        first: unsafe { *source },
        awaited: Pause(1).await,
        last: unsafe { *source },
    }
}

async unsafe fn evaluate_range(source: *mut u8) -> Range<u8> {
    (unsafe { *source })..Pause(1).await
}

fn check_aggregates() {
    let mut byte = 14;
    let source = &raw mut byte;
    let mut context = Context::from_waker(Waker::noop());

    let mut tuple = unsafe { evaluate_tuple(source) };
    let mut receiver = unsafe { Pin::new_unchecked(&mut tuple) };
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *source = 38 };
    assert_eq!(receiver.poll(&mut context), Poll::Ready((14, 47)));

    let mut array = unsafe { evaluate_array(source) };
    let mut receiver = unsafe { Pin::new_unchecked(&mut array) };
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *source = 82 };
    assert_eq!(receiver.poll(&mut context), Poll::Ready([38, 47, 82]));

    let mut fields = unsafe { evaluate_fields(source) };
    let mut receiver = unsafe { Pin::new_unchecked(&mut fields) };
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *source = 96 };
    match receiver.poll(&mut context) {
        Poll::Ready(readings) => {
            assert_eq!(
                (readings.first, readings.awaited, readings.last),
                (82, 47, 96)
            );
        }
        Poll::Pending => panic!("fields unexpectedly suspended twice"),
    }

    unsafe { *source = 17 };
    let mut range = unsafe { evaluate_range(source) };
    let mut receiver = unsafe { Pin::new_unchecked(&mut range) };
    assert!(matches!(
        receiver.as_mut().poll(&mut context),
        Poll::Pending
    ));
    unsafe { *source = 93 };
    match receiver.poll(&mut context) {
        Poll::Ready(bounds) => assert_eq!((bounds.start, bounds.end), (17, 47)),
        Poll::Pending => panic!("range unexpectedly suspended twice"),
    }
    println!("aggregate operands and range bounds retained their source order");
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
    check_aggregates();
}
