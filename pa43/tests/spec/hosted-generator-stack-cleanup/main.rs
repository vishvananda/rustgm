#![feature(gen_blocks)]

use std::sync::atomic::{AtomicU32, Ordering};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct DropDigit(u32);
impl Drop for DropDigit {
    fn drop(&mut self) {
        let old = TRACE.load(Ordering::Relaxed);
        TRACE.store(old * 10 + self.0, Ordering::Relaxed);
    }
}

fn check(enter: bool, first: u32, second: u32) {
    TRACE.store(0, Ordering::Relaxed);
    let mut stream = gen move {
        if enter {
            let _outer = DropDigit(1);
            let _inner = DropDigit(2);
        }
        yield 41;
        {
            let _ended_before_yield = DropDigit(3);
        }
        yield 43;
        DropDigit(5);
        let _ended_on_return = DropDigit(4);
    };
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    assert_eq!(stream.next(), Some(41));
    assert_eq!(TRACE.load(Ordering::Relaxed), first);
    let mut moved = stream;
    assert_eq!(moved.next(), Some(43));
    assert_eq!(TRACE.load(Ordering::Relaxed), second);
    assert_eq!(moved.next(), None);
    assert_eq!(TRACE.load(Ordering::Relaxed), second * 100 + 54);
    drop(moved);
    assert_eq!(TRACE.load(Ordering::Relaxed), second * 100 + 54);
}

fn main() {
    check(true, 21, 213);
    check(false, 0, 3);
    println!("generator stack scopes clean up before either suspension and on return");
}
