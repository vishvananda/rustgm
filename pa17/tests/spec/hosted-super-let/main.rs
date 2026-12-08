#![feature(super_let)]

use std::{
    pin::pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

static TRACE: AtomicU32 = AtomicU32::new(0);

struct Probe(u32);

impl Drop for Probe {
    fn drop(&mut self) {
        TRACE.store(TRACE.load(Relaxed) * 10 + self.0, Relaxed);
    }
}

fn read(probe: &Probe) -> u32 {
    probe.0
}

fn main() {
    {
        let outer = Probe(1);
        let borrowed = 'result: {
            let inner = Probe(2);
            super let mut extended = Probe(3);
            assert_eq!(read(&inner), 2);
            break 'result &mut extended;
        };
        assert_eq!(TRACE.load(Relaxed), 2);
        borrowed.0 = 4;
        assert_eq!(read(&outer), 1);
    }
    assert_eq!(TRACE.load(Relaxed), 241);

    assert_eq!(
        read({
            super let temporary = Probe(5);
            &temporary
        }),
        5
    );
    assert_eq!(TRACE.load(Relaxed), 2415);

    {
        let mut pinned = pin!(Probe(6));
        pinned.as_mut().get_mut().0 = 7;
        assert_eq!(TRACE.load(Relaxed), 2415);
    }
    assert_eq!(TRACE.load(Relaxed), 24157);
    println!("super-let drop trace: {}", TRACE.load(Relaxed));
}
