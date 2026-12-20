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
fn run<F: Future<Output = u32>>(future: F, state: &Cell<u32>) {
    let mut task = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    assert!(task.as_mut().poll(&mut cx).is_pending());
    state.set(41);
    if let Poll::Ready(n) = task.as_mut().poll(&mut cx) {
        println!("{}", n);
    }
}
fn shared() {
    let n = Cell::new(0);
    let f = async {
        Pause(false).await;
        n.get() + 1
    };
    run(f, &n);
}
fn mutating() {
    let n = Cell::new(0);
    let mut v = 1u32;
    let f = async {
        Pause(false).await;
        v += n.get();
        v
    };
    run(f, &n);
    assert_eq!(v, 42);
}
fn sibling() {
    let n = Cell::new(0);
    let mut pair = (1u32, String::new());
    let f = async {
        Pause(false).await;
        pair.0 += n.get();
        pair.0
    };
    drop(pair.1);
    run(f, &n);
    assert_eq!(pair.0, 42);
}
fn edit<T: Default, R>(c: &Cell<T>, f: impl FnOnce(&mut T) -> R) -> R {
    let mut data = c.take();
    let r = f(&mut data);
    c.set(data);
    r
}
fn closure() {
    let n = Cell::new(0);
    let pending = Cell::new(vec![0u32, 1]);
    let f = async {
        Pause(false).await;
        edit(&pending, |xs| {
            xs.retain_mut(|x| *x > 0);
            n.get() + xs[0]
        })
    };
    run(f, &n);
    assert_eq!(pending.take().len(), 1);
}
fn moved() {
    let n = Cell::new(0);
    let value = String::from("x");
    let f = async {
        drop(value);
        Pause(false).await;
        n.get() + 1
    };
    run(f, &n);
}
fn cancel() {
    let mut v = 1u32;
    {
        let mut f = pin!(async {
            v += 1;
            Pause(false).await;
            v = 99;
        });
        let mut cx = Context::from_waker(Waker::noop());
        assert!(f.as_mut().poll(&mut cx).is_pending());
    }
    println!("{}", v + 40);
}
fn main() {
    shared();
    mutating();
    sibling();
    closure();
    moved();
    cancel();
}
