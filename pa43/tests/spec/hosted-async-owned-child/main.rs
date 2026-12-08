use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Token(u32);
impl Drop for Token {
    fn drop(&mut self) {
        let prior = TRACE.load(Ordering::Relaxed);
        TRACE.store(prior * 10 + self.0, Ordering::Relaxed);
    }
}

struct Child {
    digit: u32,
    polled: bool,
}
impl Future for Child {
    type Output = Token;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Token> {
        let this = unsafe { self.get_unchecked_mut() };
        if this.polled {
            Poll::Ready(Token(this.digit))
        } else {
            this.polled = true;
            Poll::Pending
        }
    }
}

async fn relay() -> Token {
    {
        let first = Child {
            digit: 1,
            polled: false,
        }
        .await;
        let _other = Token(2);
        drop(first);
    }
    Child {
        digit: 3,
        polled: false,
    }
    .await
}

fn main() {
    let mut future = relay();
    let mut pin = unsafe { Pin::new_unchecked(&mut future) };
    let mut context = Context::from_waker(Waker::noop());

    assert!(pin.as_mut().poll(&mut context).is_pending());
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    assert!(pin.as_mut().poll(&mut context).is_pending());
    assert_eq!(TRACE.load(Ordering::Relaxed), 12);

    let token = match pin.poll(&mut context) {
        Poll::Ready(token) => token,
        Poll::Pending => panic!("second child must finish"),
    };
    drop(future);
    assert_eq!(TRACE.load(Ordering::Relaxed), 12);
    assert_eq!(token.0, 3);
    drop(token);
    assert_eq!(TRACE.load(Ordering::Relaxed), 123);
    println!("owned child await moves only the active Ready payload");
}
