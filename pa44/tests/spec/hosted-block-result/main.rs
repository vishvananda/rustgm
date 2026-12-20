use std::future::Future;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};
struct Pause(bool);
impl Future for Pause {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            Poll::Pending
        }
    }
}
fn main() {
    #[cfg(not(early_write))]
    let n = 42u32;
    #[cfg(early_write)]
    let mut n = 42u32;
    let mut f = pin!(async {
        Pause(false).await;
        &n
    });
    let mut cx = Context::from_waker(Waker::noop());
    assert!(f.as_mut().poll(&mut cx).is_pending());
    if let Poll::Ready(p) = f.as_mut().poll(&mut cx) {
        #[cfg(early_write)]
        {
            n += 1;
        }
        println!("{}", p)
    }
}
