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

fn main() {
    let mut stream = gen {
        yield DropDigit(1);
        {
            let _local = DropDigit(2);
        }
        let item = DropDigit(3);
        yield item;
    };
    let first = stream.next().unwrap();
    assert_eq!(TRACE.load(Ordering::Relaxed), 0);
    let mut moved = stream;
    let third = moved.next().unwrap();
    assert_eq!(TRACE.load(Ordering::Relaxed), 2);
    assert!(moved.next().is_none());
    assert!(moved.next().is_none());
    drop(moved);
    assert_eq!(TRACE.load(Ordering::Relaxed), 2);
    drop(third);
    drop(first);
    assert_eq!(TRACE.load(Ordering::Relaxed), 231);
    println!("generator transfers owned items to its caller across resumes");
}
