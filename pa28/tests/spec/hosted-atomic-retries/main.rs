use std::hint::spin_loop;
use std::sync::atomic::{
    AtomicBool, AtomicI64, AtomicPtr, AtomicU16, AtomicU32,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};
use std::thread;

fn await_phase(phase: &AtomicU32, expected: u32) {
    while phase.load(Acquire) != expected {
        spin_loop();
    }
}

fn interrupt(phase: &AtomicU32) {
    phase.store(1, Release);
    await_phase(phase, 2);
}

fn bool_retry() -> (bool, bool, bool) {
    let value = AtomicBool::new(false);
    let phase = AtomicU32::new(0);
    let (observed, attempts) = thread::scope(|scope| {
        scope.spawn(|| {
            await_phase(&phase, 1);
            value.store(true, Release);
            phase.store(2, Release);
        });
        let mut attempts = 0;
        let observed = value.update(AcqRel, Acquire, |entry| {
            attempts += 1;
            if !entry {
                interrupt(&phase);
            }
            !entry
        });
        (observed, attempts)
    });
    (observed, attempts >= 2, value.load(Relaxed))
}

fn signed_decline() -> (i64, bool, i64) {
    let value = AtomicI64::new(-4);
    let phase = AtomicU32::new(0);
    let (declined, attempts) = thread::scope(|scope| {
        scope.spawn(|| {
            await_phase(&phase, 1);
            value.store(-17, Release);
            phase.store(2, Release);
        });
        let mut attempts = 0;
        let rejected = value.try_update(AcqRel, Acquire, |entry| {
            attempts += 1;
            if entry == -4 {
                interrupt(&phase);
                Some(99)
            } else {
                None
            }
        });
        (rejected.unwrap_err(), attempts)
    });
    (declined, attempts >= 2, value.load(Relaxed))
}

fn unsigned_retry() -> (u16, bool, u16) {
    let value = AtomicU16::new(17);
    let phase = AtomicU32::new(0);
    let (observed, attempts) = thread::scope(|scope| {
        scope.spawn(|| {
            await_phase(&phase, 1);
            value.store(u16::MAX, Release);
            phase.store(2, Release);
        });
        let mut attempts = 0;
        let observed = value.update(AcqRel, Acquire, |entry| {
            attempts += 1;
            if entry == 17 {
                interrupt(&phase);
            }
            entry.wrapping_add(1)
        });
        (observed, attempts)
    });
    (observed, attempts >= 2, value.load(Relaxed))
}

fn address(value: &u8) -> *mut u8 {
    value as *const u8 as *mut u8
}

fn pointer_retry() -> (u8, bool, u8) {
    let data = [5u8, 19, 43];
    let value = AtomicPtr::new(address(&data[0]));
    let phase = AtomicU32::new(0);
    let (previous, attempts) = thread::scope(|scope| {
        scope.spawn(|| {
            await_phase(&phase, 1);
            value.store(address(&data[1]), Release);
            phase.store(2, Release);
        });
        let mut attempts = 0;
        let previous = value
            .try_update(AcqRel, Acquire, |entry| {
                attempts += 1;
                if entry == address(&data[0]) {
                    interrupt(&phase);
                }
                Some(address(&data[2]))
            })
            .unwrap_or(core::ptr::null_mut());
        (previous, attempts)
    });
    assert!(!previous.is_null());
    // All three pointers retain the original live shared array as backing.
    (unsafe { *previous }, attempts >= 2, unsafe {
        *value.load(Relaxed)
    })
}

fn main() {
    let (old, retried, end) = bool_retry();
    println!("{old} {retried} {end}");
    let (old, retried, end) = signed_decline();
    println!("{old} {retried} {end}");
    let (old, retried, end) = unsigned_retry();
    println!("{old} {retried} {end}");
    let (old, retried, end) = pointer_retry();
    println!("{old} {retried} {end}");
}
