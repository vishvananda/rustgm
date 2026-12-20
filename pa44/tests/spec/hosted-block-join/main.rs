use std::cell::Cell;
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
fn drive<X, Y>(left: X, right: Y) -> Result<u32, String>
where
    X: Future<Output = Result<u32, String>>,
    Y: Future<Output = Result<u32, String>>,
{
    let left = pin!(left);
    let mut left = Some(left);
    let right = pin!(right);
    let mut right = Some(right);
    let mut cx = Context::from_waker(Waker::noop());
    let mut total = 0;
    loop {
        if let Some(task) = right.as_mut() {
            if let Poll::Ready(value) = task.as_mut().poll(&mut cx) {
                right = None;
                total += value?;
            }
        }
        if let Some(task) = left.as_mut() {
            if let Poll::Ready(value) = task.as_mut().poll(&mut cx) {
                left = None;
                total += value?;
            }
        }
        if left.is_none() && right.is_none() {
            return Ok(total);
        }
    }
}
struct Alert<'a>(&'a Cell<u32>);
impl Drop for Alert<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}
fn main() {
    let count = Cell::new(0);
    let alert0 = Alert(&count);
    let alert1 = Alert(&count);
    let alert2 = Alert(&count);
    let alert3 = Alert(&count);
    let left = async {
        Pause(false).await;
        Ok(count.get() + 1)
    };
    let right = async {
        Pause(false).await;
        drop(alert0);
        drop(alert1);
        drop(alert2);
        drop(alert3);
        count.set(41);
        Ok(0)
    };
    println!("{}", drive(left, right).unwrap());
}
