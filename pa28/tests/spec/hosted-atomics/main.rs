use std::hint::spin_loop;
use std::sync::atomic::{
    AtomicBool, AtomicI16, AtomicI64, AtomicIsize, AtomicPtr, AtomicU8, AtomicU32, AtomicU64,
    AtomicUsize,
    Ordering::{AcqRel, Acquire, Relaxed, Release, SeqCst},
    compiler_fence, fence,
};
use std::thread;

fn main() {
    let flag = AtomicBool::new(true);
    let byte = AtomicU8::new(250);
    let word = AtomicI16::new(7);
    let count = AtomicU32::new(12);
    let signed = AtomicI64::new(81);
    let wide = AtomicU64::new(5);
    let pointer_word = AtomicUsize::new(1);
    let signed_pointer_word = AtomicIsize::new(10);
    let mut data = [5u8, 19];
    let pointer = AtomicPtr::new(data.as_mut_ptr());
    let old_flag = flag.fetch_nand(true, Relaxed);
    let old_byte = byte.fetch_add(10, Release);
    let old_word = word.fetch_min(-5, Acquire);
    let old_count = count.compare_exchange(12, 22, AcqRel, Acquire).unwrap_or(0);
    let old_signed = signed.fetch_xor(-1, SeqCst);
    let old_wide = wide.fetch_max(9_223_372_036_854_775_809, Acquire);
    let old_pointer_word = pointer_word.fetch_or(2, AcqRel);
    let old_signed_pointer_word = signed_pointer_word.swap(-11, Relaxed);
    let old_pointer = pointer.fetch_ptr_add(1, SeqCst);
    compiler_fence(Acquire);
    fence(SeqCst);
    println!(
        "{old_flag} {} {old_byte} {} {old_word} {} {old_count} {}",
        flag.load(Acquire),
        byte.load(Relaxed),
        word.load(Acquire),
        count.load(Relaxed)
    );
    println!(
        "{old_signed} {} {old_wide} {} {old_pointer_word} {} {old_signed_pointer_word} {}",
        signed.load(Acquire),
        wide.load(Acquire),
        pointer_word.load(SeqCst),
        signed_pointer_word.load(SeqCst)
    );
    println!("{} {}", unsafe { *old_pointer }, unsafe {
        *pointer.load(Acquire)
    });
    let mut access = AtomicU32::new(9);
    *access.get_mut() = 13;
    let accepted = access.try_update(AcqRel, Acquire, |value| Some(value + 5)).unwrap_or(0);
    let declined = access.try_update(AcqRel, Acquire, |_| None).unwrap_err();
    let updated = access.update(AcqRel, Relaxed, |value| value ^ 3);
    let borrowed = unsafe { AtomicU32::from_ptr(access.as_ptr()) };
    let previous = borrowed.swap(27, Release);
    println!("{accepted} {declined} {updated} {previous} {}", access.into_inner());
    check_retry();
}

fn check_retry() {
    let value = AtomicU32::new(11);
    let phase = AtomicU32::new(0);
    let (previous, attempts) = thread::scope(|scope| {
        scope.spawn(|| {
            while phase.load(Acquire) != 1 {
                spin_loop();
            }
            value.store(20, Release);
            phase.store(2, Release);
        });
        let mut attempts = 0u32;
        let previous = value
            .try_update(AcqRel, Acquire, |observed| {
                attempts += 1;
                if observed == 11 {
                    phase.store(1, Release);
                    while phase.load(Acquire) != 2 {
                        spin_loop();
                    }
                }
                Some(observed + 1)
            })
            .unwrap_or(0);
        (previous, attempts)
    });
    println!("{previous} {} {}", attempts >= 2, value.load(Relaxed));
}
