use std::arch::x86_64::{__rdtscp, _mm_lfence, _rdtsc};
use std::hint::black_box;

fn main() {
    let read = black_box(__rdtscp as unsafe fn(*mut u32) -> u64);
    let mut aux = u32::MAX;
    let (start, stamp, end) = unsafe {
        _mm_lfence();
        let start = _rdtsc();
        _mm_lfence();
        let stamp = read(black_box(&raw mut aux));
        _mm_lfence();
        (start, stamp, _rdtsc())
    };
    assert!(start != 0 && start <= stamp && stamp <= end);
    assert_ne!(aux, u32::MAX);
    println!("both outputs observed");
}
