use std::cell::UnsafeCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

trait Label<'a> {
    fn label(&'a self) -> &'a str;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Entry<T: for<'a> Label<'a>> {
    id: u32,
    item: T,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Name(&'static str);

impl<'a> Label<'a> for Name {
    fn label(&'a self) -> &'a str {
        self.0
    }
}

struct Fnv(u64);
impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(1_099_511_628_211);
        }
    }
}

struct YieldOnce(bool);
impl Future for YieldOnce {
    type Output = u32;
    fn poll(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<u32> {
        if self.0 {
            Poll::Ready(7)
        } else {
            self.0 = true;
            Poll::Pending
        }
    }
}

async fn async_sum(base: u32) -> u32 {
    let a = YieldOnce(false).await;
    let b = YieldOnce(false).await;
    base + a + b
}

fn noop_waker() -> Waker {
    unsafe fn clone(_: *const ()) -> RawWaker {
        RawWaker::new(core::ptr::null(), &VTABLE)
    }
    unsafe fn noop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    // SAFETY: vtable functions are pure no-ops over a null data pointer.
    unsafe { Waker::from_raw(RawWaker::new(core::ptr::null(), &VTABLE)) }
}

fn block_on<F: Future>(mut fut: F) -> F::Output {
    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);
    // SAFETY: `fut` stays pinned on this stack frame for the loop's lifetime.
    let mut pinned = unsafe { Pin::new_unchecked(&mut fut) };
    loop {
        if let Poll::Ready(val) = pinned.as_mut().poll(&mut cx) {
            return val;
        }
    }
}

extern "C" fn c_mix(a: u32, b: u32) -> u32 {
    a.wrapping_mul(3).wrapping_add(b)
}

const CONST_BITS: u32 = u32::from_le_bytes([1, 2, 0, 0]);

fn main() {
    let e = Entry {
        id: 5,
        item: Name("pa45"),
    };
    let e2 = e.clone();
    let mut h1 = Fnv(14_695_981_039_346_656_037);
    let mut h2 = Fnv(14_695_981_039_346_656_037);
    e.hash(&mut h1);
    e2.hash(&mut h2);

    let cell = UnsafeCell::new(10u32);
    // SAFETY: exclusive local access to `cell`.
    unsafe {
        *cell.get() += 15;
    }
    let cell_val = unsafe { *cell.get() };

    let atom = AtomicU64::new(100);
    let prev = atom.fetch_add(23, Ordering::SeqCst);
    let swapped = atom.compare_exchange(123, 200, Ordering::SeqCst, Ordering::SeqCst);

    let mut map = BTreeMap::new();
    map.insert("beta", 2u32);
    map.insert("alpha", 1u32);
    let keys: Vec<&str> = map.keys().copied().collect();

    let async_val = block_on(async_sum(c_mix(4, 6)));

    println!(
        "entry={:?} eq={} hash_eq={} cell={} atom={}:{:?} keys={:?} const={} async={}",
        e,
        e == e2,
        h1.finish() == h2.finish(),
        cell_val,
        prev,
        swapped,
        keys,
        CONST_BITS,
        async_val,
    );
}
