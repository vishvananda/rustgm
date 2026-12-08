use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct DropDigit(u32);
impl Drop for DropDigit {
    fn drop(&mut self) {
        let old = TRACE.load(Ordering::Relaxed);
        TRACE.store(old * 10 + self.0, Ordering::Relaxed);
    }
}

struct Pause(bool);
impl Future for Pause {
    type Output = u32;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u32> {
        let this = unsafe { self.get_unchecked_mut() };
        if this.0 {
            Poll::Ready(3)
        } else {
            this.0 = true;
            Poll::Pending
        }
    }
}

async fn delayed(early: bool) -> DropDigit {
    if early {
        return DropDigit(1);
    }
    let digit = Pause(false).await;
    let _local = DropDigit(2);
    DropDigit(digit)
}

async fn immediate() -> DropDigit {
    let _local = DropDigit(4);
    DropDigit(5)
}

fn check_delayed(early: bool) {
    TRACE.store(0, Ordering::Relaxed);
    let mut future = delayed(early);
    let mut pin = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());
    if !early {
        assert!(pin.as_mut().poll(&mut context).is_pending());
        assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    }
    let value = match pin.poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("second poll must finish"),
    };
    drop(future);
    assert_eq!(TRACE.load(Ordering::Relaxed), if early { 0 } else { 2 });
    drop(value);
    assert_eq!(TRACE.load(Ordering::Relaxed), if early { 1 } else { 23 });
}

fn check_immediate() {
    TRACE.store(0, Ordering::Relaxed);
    let mut future = immediate();
    let pin = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());
    let value = match pin.poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("future has no await"),
    };
    drop(future);
    assert_eq!(TRACE.load(Ordering::Relaxed), 4);
    drop(value);
    assert_eq!(TRACE.load(Ordering::Relaxed), 45);
}

fn main() {
    check_delayed(false);
    check_delayed(true);
    check_immediate();
    println!("async Ready transfers the output before lexical destruction");
}
