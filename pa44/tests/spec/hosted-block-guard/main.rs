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
struct Watch<'a>(&'a mut u32);
impl Drop for Watch<'_> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}
fn main() {
    let mut n = 41u32;
    {
        let mut f = pin!(async {
            let watch = Watch(&mut n);
            Pause(false).await;
            drop(watch);
        });
        let mut cx = Context::from_waker(Waker::noop());
        assert!(f.as_mut().poll(&mut cx).is_pending());
        #[cfg(early_write)]
        {
            n += 1;
        }
    }
    println!("{}", n);
}
