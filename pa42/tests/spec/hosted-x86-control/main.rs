#![allow(deprecated)]

use std::{
    arch::x86_64::{_mm_getcsr, _mm_lfence, _mm_mfence, _mm_setcsr, _mm_sfence},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

static WORD: AtomicU32 = AtomicU32::new(0);

fn main() {
    unsafe {
        let original = _mm_getcsr();
        let changed = original ^ 0x2000;
        _mm_setcsr(changed);
        let observed = _mm_getcsr();
        _mm_setcsr(original);
        assert_eq!(observed, changed);
        assert_eq!(_mm_getcsr(), original);

        WORD.store(17, Relaxed);
        _mm_sfence();
        let first = WORD.load(Relaxed);
        _mm_lfence();
        WORD.store(first + 24, Relaxed);
        _mm_mfence();
        assert_eq!(WORD.load(Relaxed), 41);
    }
    println!("MXCSR restored; three x86 fences");
}
